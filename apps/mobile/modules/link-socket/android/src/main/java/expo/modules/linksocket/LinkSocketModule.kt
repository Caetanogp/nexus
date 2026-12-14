package expo.modules.linksocket

import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import javax.net.ssl.HostnameVerifier
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLException
import javax.net.ssl.TrustManager
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString

/**
 * A device link's direct path over TLS (section 10.9 of the device link contract): a WebSocket to a computer's
 * `wss://` private address, with OkHttp, whose TLS accepts exactly the certificate with the pin the computer's `hello`
 * gave (`PinnedTrustManager`) and verifies no host name. Android release builds refuse cleartext `ws://`; this is how
 * Android reaches a computer directly. There is no fallback to `ws://`.
 *
 * The app's JavaScript wraps it as the link's socket (`src/pinned-link-socket.ts`). Each socket has the id JavaScript
 * gives `open`; every event names it. Bytes cross as `ByteArray` here and `Uint8Array` there, both ways.
 */
class LinkSocketModule : Module() {
  private class Entry {
    @Volatile var socket: WebSocket? = null
    @Volatile var opened = false
  }

  private val sockets = ConcurrentHashMap<String, Entry>()

  // The link pings on its own; no read timeout, as React Native's WebSocket.
  private val base: OkHttpClient by lazy {
    OkHttpClient.Builder()
      .connectTimeout(10, TimeUnit.SECONDS)
      .writeTimeout(10, TimeUnit.SECONDS)
      .readTimeout(0, TimeUnit.MILLISECONDS)
      .build()
  }

  override fun definition() = ModuleDefinition {
    Name("NexusLinkSocket")

    /**
     * `open`: `{id}`. `message`: `{id, data}` for a binary frame (`data`: `Uint8Array`), `{id, text}` for a text
     * frame. `close`: `{id, code, reason}`. `error`: `{id, message}`, after which the socket is gone (no `close`).
     */
    Events("open", "message", "close", "error")

    /** Starts connecting to `url` (`wss://`) with the certificate pinned to `pin` (43 characters of base64url). */
    Function("open") { id: String, url: String, pin: String ->
      require(url.startsWith("wss://", ignoreCase = true)) { "A pinned connection needs a wss:// address." }
      val pinBytes = PinCheck.decode(pin)
        ?: throw IllegalArgumentException("The certificate pin is not 43 characters of base64url.")
      val trust = PinnedTrustManager(pinBytes)
      val tls = SSLContext.getInstance("TLS")
      tls.init(null, arrayOf<TrustManager>(trust), null)
      val client = base.newBuilder()
        .sslSocketFactory(tls.socketFactory, trust)
        .hostnameVerifier(HostnameVerifier { _, _ -> true })
        .build()
      val request = Request.Builder().url(url).build()
      val entry = Entry()
      sockets.put(id, entry)?.socket?.cancel()
      entry.socket = client.newWebSocket(request, Listener(id, entry))
    }

    /** One binary frame; nothing for a socket that is gone. */
    Function("send") { id: String, data: ByteArray ->
      sockets[id]?.socket?.send(data.toByteString())
      Unit
    }

    /**
     * An open socket closes gracefully (its `close` event follows the computer's answer). One still connecting, or a
     * close code OkHttp refuses, ends at once with a `close` event.
     */
    Function("close") { id: String, code: Int, reason: String ->
      val entry = sockets[id] ?: return@Function
      val socket = entry.socket
      val graceful = entry.opened && socket != null && try {
        socket.close(code, reason.ifEmpty { null })
      } catch (e: IllegalArgumentException) {
        false
      }
      if (!graceful && sockets.remove(id, entry)) {
        socket?.cancel()
        sendEvent("close", mapOf("id" to id, "code" to code, "reason" to reason))
      }
    }

    OnDestroy {
      for (entry in sockets.values) entry.socket?.cancel()
      sockets.clear()
    }
  }

  /** One socket's events, while it is still the one under its id. */
  private inner class Listener(private val id: String, private val entry: Entry) : WebSocketListener() {
    private fun current() = sockets[id] === entry

    override fun onOpen(webSocket: WebSocket, response: Response) {
      if (!current()) return
      entry.opened = true
      sendEvent("open", mapOf("id" to id))
    }

    override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
      if (current()) sendEvent("message", mapOf("id" to id, "data" to bytes.toByteArray()))
    }

    override fun onMessage(webSocket: WebSocket, text: String) {
      if (current()) sendEvent("message", mapOf("id" to id, "text" to text))
    }

    override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
      // Answer the computer's close frame; a code OkHttp may not send back (1005: none was given) is answered 1000.
      try {
        webSocket.close(code, null)
      } catch (e: IllegalArgumentException) {
        webSocket.close(1000, null)
      }
      finish(code, reason)
    }

    override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
      finish(code, reason)
    }

    override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
      if (!sockets.remove(id, entry)) return
      // No address in the text: the link reads an HTTP status out of an error's message.
      val message = when {
        response != null -> "Expected HTTP 101 response but was '${response.code}'"
        t is SSLException -> "TLS failed: the computer's certificate does not match its pin, or the handshake broke."
        else -> "The connection failed (${t.javaClass.simpleName})."
      }
      sendEvent("error", mapOf("id" to id, "message" to message))
    }

    private fun finish(code: Int, reason: String) {
      if (sockets.remove(id, entry)) sendEvent("close", mapOf("id" to id, "code" to code, "reason" to reason))
    }
  }
}
