package dev.kfyls.tgwsmobile

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.os.Build
import android.os.IBinder
import java.io.File

/**
 * Foreground-сервис, который держит бинарник tg-ws-mobile живым, пока
 * пользователь не остановит прокси. Сам прокси по дизайну «засыпает» вместе
 * с телефоном (нет фоновых таймеров — всё на epoll), поэтому сервис не
 * будит устройство и не расходует батарею в Doze.
 */
class ProxyService : Service() {

    private var process: Process? = null

    @Volatile
    private var running: Boolean = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> stopProxy()
            else -> startProxy()
        }
        return START_STICKY
    }

    private fun notificationManager(): NotificationManager =
        getSystemService(NotificationManager::class.java)

    private fun startProxy() {
        if (running) return

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                "TG WS Proxy",
                NotificationManager.IMPORTANCE_LOW,
            )
            notificationManager().createNotificationChannel(channel)
        }
        startForeground(NOTIF_ID, buildNotification("Запускаю прокси…"))

        try {
            // 1. Достаём бинарник своей архитектуры из assets.
            val supported = setOf("arm64-v8a", "armeabi-v7a", "x86_64")
            val abi = Build.SUPPORTED_ABIS.firstOrNull { it in supported }
                ?: "arm64-v8a"
            val bin = File(filesDir, "tg-ws-mobile")
            assets.open("$abi/tg-ws-mobile").use { input ->
                bin.outputStream().use { output -> input.copyTo(output) }
            }
            bin.setExecutable(true, false)

            // 2. Запускаем прокси на локальном порту (+ CF Worker fallback,
            //    если пользователь указал домен).
            val args = mutableListOf(
                bin.absolutePath,
                "--host", HOST,
                "--port", PORT.toString(),
            )
            val worker = getSharedPreferences(PREFS, MODE_PRIVATE)
                .getString("worker", null)
            if (!worker.isNullOrBlank()) {
                args.add("--cf-worker")
                args.add(worker)
            }
            val pb = ProcessBuilder(args)
            pb.redirectErrorStream(true)
            process = pb.start()
            running = true

            // 3. Читаем лог: извлекаем secret и показываем его в уведомлении.
            val nm = notificationManager()
            Thread {
                val reader = process?.inputStream?.bufferedReader()
                reader?.forEachLine { line ->
                    android.util.Log.i(TAG, line)
                    Regex("secret:\\s*dd([0-9a-fA-F]{32})").find(line)?.let { m ->
                        getSharedPreferences(PREFS, MODE_PRIVATE)
                            .edit().putString("secret", m.groupValues[1]).apply()
                        nm.notify(NOTIF_ID, buildNotification(statusText(m.groupValues[1])))
                    }
                }
                running = false
                nm.notify(NOTIF_ID, buildNotification("Прокси остановлен"))
            }.start()
        } catch (e: Exception) {
            android.util.Log.e(TAG, "failed to start proxy", e)
            running = false
            notificationManager()
                .notify(NOTIF_ID, buildNotification("Ошибка запуска: ${e.message}"))
        }
    }

    private fun statusText(secret: String): String =
        "Работает на $HOST:$PORT\nКлюч: dd$secret"

    private fun stopProxy() {
        process?.destroy()
        process = null
        running = false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            stopForeground(STOP_FOREGROUND_REMOVE)
        } else {
            @Suppress("DEPRECATION")
            stopForeground(true)
        }
        stopSelf()
    }

    override fun onDestroy() {
        process?.destroy()
        process = null
        super.onDestroy()
    }

    private fun buildNotification(text: String): Notification {
        val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            PendingIntent.FLAG_IMMUTABLE
        } else {
            0
        }
        val contentIntent = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), flags,
        )
        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Notification.Builder(this, CHANNEL_ID)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }
        return builder
            .setSmallIcon(android.R.drawable.presence_online)
            .setContentTitle("TG WS Proxy")
            .setContentText(text)
            .setContentIntent(contentIntent)
            .setOngoing(true)
            .build()
    }

    companion object {
        const val ACTION_START = "dev.kfyls.tgwsmobile.START"
        const val ACTION_STOP = "dev.kfyls.tgwsmobile.STOP"
        const val PREFS = "tgws"
        private const val CHANNEL_ID = "tgws-proxy"
        private const val NOTIF_ID = 1
        private const val HOST = "127.0.0.1"
        private const val PORT = 1443
        private const val TAG = "TgWsMobile"
    }
}