package app.marquee.android

import android.security.keystore.KeyGenParameterSpec
import java.io.InputStream
import java.io.OutputStream
import java.security.Key
import java.security.KeyStoreSpi
import java.security.Provider
import java.security.SecureRandom
import java.security.Security
import java.security.cert.Certificate
import java.security.spec.AlgorithmParameterSpec
import java.util.Collections
import java.util.Date
import java.util.Enumeration
import javax.crypto.KeyGeneratorSpi
import javax.crypto.SecretKey
import javax.crypto.spec.SecretKeySpec

/**
 * An in-memory "AndroidKeyStore" for Robolectric, which has none: the secrets file can then be written, so a debrid
 * tombstone is stored and a disconnect reaches the core as on a device. Install it before the session opens.
 */
internal object TestKeystore {
    private val keys = HashMap<String, Key>()

    fun install() {
        if (Security.getProvider(NAME) == null) Security.addProvider(Keys())
    }

    private class Keys : Provider(NAME, "1.0", "in-memory keys for tests") {
        init {
            put("KeyStore.$NAME", Store::class.java.name)
            put("KeyGenerator.AES", AesGenerator::class.java.name)
        }
    }

    class Store : KeyStoreSpi() {
        override fun engineGetKey(
            alias: String,
            password: CharArray?,
        ): Key? = synchronized(keys) { keys[alias] }

        override fun engineGetCertificateChain(alias: String): Array<Certificate>? = null

        override fun engineGetCertificate(alias: String): Certificate? = null

        override fun engineGetCreationDate(alias: String): Date? = null

        override fun engineSetKeyEntry(
            alias: String,
            key: Key,
            password: CharArray?,
            chain: Array<out Certificate>?,
        ) {
            synchronized(keys) { keys[alias] = key }
        }

        override fun engineSetKeyEntry(
            alias: String,
            key: ByteArray,
            chain: Array<out Certificate>?,
        ) = throw UnsupportedOperationException()

        override fun engineSetCertificateEntry(
            alias: String,
            cert: Certificate,
        ) = throw UnsupportedOperationException()

        override fun engineDeleteEntry(alias: String) {
            synchronized(keys) { keys.remove(alias) }
        }

        override fun engineAliases(): Enumeration<String> =
            synchronized(keys) { Collections.enumeration(keys.keys.toList()) }

        override fun engineContainsAlias(alias: String): Boolean = synchronized(keys) { alias in keys }

        override fun engineSize(): Int = synchronized(keys) { keys.size }

        override fun engineIsKeyEntry(alias: String): Boolean = engineContainsAlias(alias)

        override fun engineIsCertificateEntry(alias: String): Boolean = false

        override fun engineGetCertificateAlias(cert: Certificate): String? = null

        override fun engineStore(
            stream: OutputStream?,
            password: CharArray?,
        ) = Unit

        override fun engineLoad(
            stream: InputStream?,
            password: CharArray?,
        ) = Unit
    }

    class AesGenerator : KeyGeneratorSpi() {
        private var alias: String? = null
        private var random = SecureRandom()

        override fun engineInit(random: SecureRandom?) {
            if (random != null) this.random = random
        }

        override fun engineInit(
            params: AlgorithmParameterSpec?,
            random: SecureRandom?,
        ) {
            alias = (params as? KeyGenParameterSpec)?.keystoreAlias
            engineInit(random)
        }

        override fun engineInit(
            keysize: Int,
            random: SecureRandom?,
        ) = engineInit(random)

        override fun engineGenerateKey(): SecretKey {
            val key = SecretKeySpec(ByteArray(32).also(random::nextBytes), "AES")
            alias?.let { synchronized(keys) { keys[it] = key } }
            return key
        }
    }

    private const val NAME = "AndroidKeyStore"
}
