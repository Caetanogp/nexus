package expo.modules.linksocket

import android.util.Base64
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.X509TrustManager

/**
 * The certificate pin of a device link's direct path over TLS: base64url, no padding, of the SHA-256 of the
 * computer's self-signed certificate (DER), as the computer's `hello.directTls.cert` gives it.
 */
internal object PinCheck {
  /** A SHA-256 digest's length. */
  const val PIN_BYTES = 32
  private val PIN_TEXT = Regex("^[A-Za-z0-9_-]{43}$")

  /** The pin's 32 bytes, or `null` for anything but 43 characters of base64url. */
  fun decode(pin: String): ByteArray? {
    if (!PIN_TEXT.matches(pin)) return null
    val bytes = try {
      Base64.decode(pin, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)
    } catch (e: IllegalArgumentException) {
      return null
    }
    return if (bytes.size == PIN_BYTES) bytes else null
  }

  /** Whether `certificate` (DER) is the pinned one: its SHA-256 equals `pin`, compared in constant time. */
  fun matches(certificate: ByteArray, pin: ByteArray): Boolean =
    MessageDigest.isEqual(MessageDigest.getInstance("SHA-256").digest(certificate), pin)
}

/**
 * Trusts exactly one server certificate: the leaf whose SHA-256 is the pin. Names, dates and the chain are not
 * checked (the certificate is self-signed and the address is an IP); any other certificate fails the handshake. TLS
 * adds no trust here: the link's own handshake inside authenticates the computer. It only satisfies Android's refusal
 * of cleartext.
 */
internal class PinnedTrustManager(private val pin: ByteArray) : X509TrustManager {
  override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
    throw CertificateException("This connection takes no client certificates.")
  }

  override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
    val leaf = chain?.firstOrNull() ?: throw CertificateException("The computer sent no certificate.")
    if (!PinCheck.matches(leaf.encoded, pin)) throw CertificateException("The computer's certificate does not match its pin.")
  }

  override fun getAcceptedIssuers(): Array<X509Certificate> = arrayOf()
}
