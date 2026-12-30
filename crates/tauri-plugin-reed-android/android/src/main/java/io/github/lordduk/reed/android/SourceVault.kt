package io.github.lordduk.reed.android

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import androidx.annotation.Keep
import java.nio.ByteBuffer
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.util.UUID
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Called directly by Rust on a worker, never exposed as a JS plugin command. */
@Keep
object SourceVault {
  private const val LEGACY = "io.github.lordduk.reed.sources.v1"
  private const val PREFIX = "io.github.lordduk.reed.sources.v2."
  private const val STORE = "AndroidKeyStore"
  private const val TRANSFORMATION = "AES/GCM/NoPadding"
  private const val MAGIC = 0x52454544534b3032L // REEDSK02
  private const val HEADER = 24
  private const val IV_BYTES = 12
  private const val TAG_BITS = 128

  private fun store() = KeyStore.getInstance(STORE).apply { load(null) }

  private fun generate(id: UUID): SecretKey {
    val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE)
    val spec = KeyGenParameterSpec.Builder(
      PREFIX + id, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
    ).setKeySize(256)
      .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
      .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
      .setRandomizedEncryptionRequired(true)
      .build()
    generator.init(spec)
    return generator.generateKey()
  }

  private fun GeneralSecurityException.permanent() =
    generateSequence<Throwable>(this) { it.cause }.take(8).any { it is KeyPermanentlyInvalidatedException }

  // The old alias remains readable. New records name their own generation and
  // authenticate the header. A failed write never removes or replaces a key.
  private fun encryptionKey(store: KeyStore, cipher: Cipher): UUID {
    val latest = store.aliases().asSequence().filter { it.startsWith(PREFIX) }
      .mapNotNull { runCatching { UUID.fromString(it.removePrefix(PREFIX)) }.getOrNull() }
      .maxOrNull()
    if (latest != null) {
      try {
        val key = checkNotNull(store.getKey(PREFIX + latest, null) as? SecretKey)
        cipher.init(Cipher.ENCRYPT_MODE, key)
        return latest
      } catch (e: GeneralSecurityException) {
        if (!e.permanent()) throw e
      }
    }
    // Random suffix avoids overwriting another generation even after restoring
    // an old catalog or receiving an incomplete alias listing from the system.
    val generation = (latest?.mostSignificantBits ?: 0L) + 1L
    val id = UUID(generation, UUID.randomUUID().leastSignificantBits)
    check(!store.containsAlias(PREFIX + id))
    cipher.init(Cipher.ENCRYPT_MODE, generate(id))
    return id
  }

  @JvmStatic
  @Synchronized
  fun seal(input: ByteArray): ByteArray = try {
    require(input.isNotEmpty())
    val cipher = Cipher.getInstance(TRANSFORMATION)
    val id = encryptionKey(store(), cipher)
    val header = ByteBuffer.allocate(HEADER).putLong(MAGIC)
      .putLong(id.mostSignificantBits).putLong(id.leastSignificantBits).array()
    val iv = cipher.iv
    check(iv.size == IV_BYTES)
    cipher.updateAAD(header)
    header + iv + cipher.doFinal(input)
  } finally {
    input.fill(0)
  }

  // Empty output signals an invalid record to JNI. Transient keystore errors
  // propagate separately. Opening a record never creates a replacement key.
  @JvmStatic
  @Synchronized
  fun open(input: ByteArray): ByteArray {
    try {
      val buffer = ByteBuffer.wrap(input)
      val current = input.size >= 8 && buffer.long == MAGIC
      val offset = if (current) HEADER else 0
      if (input.size <= offset + IV_BYTES + TAG_BITS / 8) return byteArrayOf()
      val alias = if (current) PREFIX + UUID(buffer.long, buffer.long) else LEGACY
      val store = store()
      if (!store.containsAlias(alias)) return byteArrayOf()
      val key = checkNotNull(store.getKey(alias, null) as? SecretKey)
      val cipher = Cipher.getInstance(TRANSFORMATION)
      cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, input, offset, IV_BYTES))
      if (current) cipher.updateAAD(input, 0, HEADER)
      val begin = offset + IV_BYTES
      return cipher.doFinal(input, begin, input.size - begin)
    } catch (e: GeneralSecurityException) {
      if (e is AEADBadTagException || e.permanent()) return byteArrayOf()
      throw e
    } finally {
      input.fill(0)
    }
  }
}
