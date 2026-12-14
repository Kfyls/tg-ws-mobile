package dev.kfyls.tgwsmobile

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView

class MainActivity : Activity() {

    private lateinit var statusView: TextView
    private lateinit var workerEdit: EditText

    private val initialText =
        "Нажми «Подключиться в Telegram» — прокси запустится,\n" +
            "а Telegram откроется сразу со всеми данными прокси."

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(48, 96, 48, 48)
        }

        val title = TextView(this).apply {
            text = "TG WS Proxy"
            textSize = 24f
        }

        // Главная кнопка: стартует прокси и открывает Telegram с готовым
        // tg://proxy-линком (данные подставляются сами).
        val connectButton = Button(this).apply {
            text = "Подключиться в Telegram"
            textSize = 18f
            setOnClickListener { connectToTelegram() }
        }

        statusView = TextView(this).apply {
            text = initialText
            textSize = 15f
        }

        workerEdit = EditText(this).apply {
            hint = "CF Worker домен (необязательно)"
            setText(
                getSharedPreferences(ProxyService.PREFS, MODE_PRIVATE)
                    .getString("worker", "")
            )
        }

        val startButton = Button(this).apply {
            text = "Запустить прокси"
            setOnClickListener {
                saveWorker()
                startProxyService()
            }
        }

        val stopButton = Button(this).apply {
            text = "Остановить"
            setOnClickListener {
                val intent = Intent(this@MainActivity, ProxyService::class.java)
                    .setAction(ProxyService.ACTION_STOP)
                startService(intent)
            }
        }

        root.addView(title)
        root.addView(connectButton)
        root.addView(statusView)
        root.addView(workerEdit)
        root.addView(startButton)
        root.addView(stopButton)
        setContentView(root)
    }

    private fun saveWorker() {
        getSharedPreferences(ProxyService.PREFS, MODE_PRIVATE)
            .edit()
            .putString("worker", workerEdit.text.toString().trim())
            .apply()
    }

    private fun startProxyService() {
        val intent = Intent(this, ProxyService::class.java)
            .setAction(ProxyService.ACTION_START)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            startForegroundService(intent)
        } else {
            startService(intent)
        }
    }

    /** Стартует прокси, ждёт ключ и открывает Telegram с tg://proxy-линком. */
    private fun connectToTelegram() {
        saveWorker()
        startProxyService()
        Thread {
            val sp = getSharedPreferences(ProxyService.PREFS, MODE_PRIVATE)
            var secret: String? = null
            for (i in 0 until 60) {
                secret = sp.getString("secret", null)
                if (secret != null) break
                Thread.sleep(250)
            }
            val s = secret
            runOnUiThread {
                if (s == null) {
                    statusView.text =
                        "Прокси ещё стартует… нажми кнопку ещё раз через секунду."
                    return@runOnUiThread
                }
                statusView.text =
                    "Ключ для Telegram: dd$s\n" +
                        "Открываю Telegram с заполненными данными…"
                val uri = Uri.parse(
                    "tg://proxy?server=127.0.0.1&port=1443&secret=dd$s"
                )
                val intent = Intent(Intent.ACTION_VIEW, uri)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                try {
                    startActivity(intent)
                } catch (e: Exception) {
                    statusView.text =
                        "Telegram не найден. Установи Telegram и повтори."
                }
            }
        }.start()
    }

    override fun onResume() {
        super.onResume()
        val secret = getSharedPreferences(ProxyService.PREFS, MODE_PRIVATE)
            .getString("secret", null)
        if (secret != null) {
            statusView.text =
                "Ключ для Telegram: dd$secret\n\n" +
                    "Кнопка выше откроет Telegram с готовыми данными."
        }
    }
}