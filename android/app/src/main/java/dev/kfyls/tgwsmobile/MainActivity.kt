package dev.kfyls.tgwsmobile

import android.app.Activity
import android.content.Intent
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
        "Прокси не запущен.\n\n" +
            "1. Нажмите «Запустить».\n" +
            "2. В Telegram: Настройки → Прокси → Добавить прокси → MTProto.\n" +
            "   Сервер: 127.0.0.1, Порт: 1443.\n" +
            "3. Ключ появится в уведомлении прокси и здесь."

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

        statusView = TextView(this).apply {
            text = initialText
            textSize = 15f
        }

        val startButton = Button(this).apply {
            text = "Запустить"
            setOnClickListener {
                saveWorker()
                val intent = Intent(this@MainActivity, ProxyService::class.java)
                    .setAction(ProxyService.ACTION_START)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    startForegroundService(intent)
                } else {
                    startService(intent)
                }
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

        // Поле для домена CF Worker (fallback на заблокированных сетях).
        workerEdit = EditText(this).apply {
            hint = "CF Worker домен (необязательно)"
            setText(
                getSharedPreferences(ProxyService.PREFS, MODE_PRIVATE)
                    .getString("worker", "")
            )
        }

        root.addView(title)
        root.addView(statusView)
        root.addView(startButton)
        root.addView(stopButton)
        root.addView(workerEdit)
        setContentView(root)
    }

    /** Сохраняет домен Worker'а перед запуском сервиса. */
    fun saveWorker() {
        getSharedPreferences(ProxyService.PREFS, MODE_PRIVATE)
            .edit()
            .putString("worker", workerEdit.text.toString().trim())
            .apply()
    }

    override fun onResume() {
        super.onResume()
        val secret = getSharedPreferences(ProxyService.PREFS, MODE_PRIVATE)
            .getString("secret", null)
        if (secret != null) {
            statusView.text =
                "Ключ для Telegram: dd$secret\n\n" +
                    "Telegram → Настройки → Прокси → Добавить прокси → MTProto.\n" +
                    "Сервер: 127.0.0.1, Порт: 1443."
        }
    }
}