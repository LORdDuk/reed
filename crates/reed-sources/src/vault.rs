//! Encrypt only on the host. No credential read-back or native decryption command is
//! exported to the WebView. Devices without a supported vault can use session mode.
use crate::{Result, SourceError};

#[cfg(windows)]
pub(super) fn transform(input: &[u8], seal: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::{GetLastError, LocalFree, ERROR_INVALID_DATA},
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    use zeroize::Zeroize;

    let data = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into().map_err(|_| SourceError::TooLarge)?,
        pbData: input.as_ptr().cast_mut(),
    };
    struct DpapiOutput(CRYPT_INTEGER_BLOB);
    impl Drop for DpapiOutput {
        fn drop(&mut self) {
            if !self.0.pbData.is_null() {
                // SAFETY: this guard is the sole owner of the DPAPI allocation.
                unsafe {
                    std::slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
                    LocalFree(self.0.pbData.cast());
                }
            }
        }
    }
    let mut out = DpapiOutput(CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    });
    // SAFETY: DPAPI treats the input as read-only, owns output until LocalFree,
    // and never retains either pointer. Default scope is the current user.
    unsafe {
        let ok = if seal {
            CryptProtectData(
                &data,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out.0,
            )
        } else {
            CryptUnprotectData(
                &data,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out.0,
            )
        };
        if ok == 0 {
            return Err(if !seal && GetLastError() == ERROR_INVALID_DATA {
                SourceError::VaultInvalid
            } else {
                SourceError::Vault
            });
        }
        if out.0.pbData.is_null() || out.0.cbData == 0 {
            return Err(SourceError::Vault);
        }
        Ok(std::slice::from_raw_parts(out.0.pbData, out.0.cbData as usize).to_vec())
    }
}

#[cfg(target_os = "android")]
pub(super) fn transform(input: &[u8], seal: bool) -> Result<Vec<u8>> {
    use jni::{
        objects::{JByteArray, JClass, JObject, JValue},
        JavaVM,
    };
    use zeroize::Zeroizing;
    fn wipe(env: &mut jni::JNIEnv<'_>, array: &JByteArray<'_>) -> jni::errors::Result<()> {
        const ZERO: [i8; 1024] = [0; 1024];
        let len = env.get_array_length(array)? as usize;
        for offset in (0..len).step_by(ZERO.len()) {
            env.set_byte_array_region(
                array,
                offset as i32,
                &ZERO[..(len - offset).min(ZERO.len())],
            )?;
        }
        Ok(())
    }
    // tao installs the Application global reference when the activity starts.
    // Native worker threads need the application's loader to find our Kotlin class.
    let ctx = ndk_context::android_context();
    // SAFETY: both handles are borrowed from the process-wide Android context.
    // Neither is released here; the attach guard covers all local references.
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }.map_err(|_| SourceError::Vault)?;
    let mut env = vm.attach_current_thread().map_err(|_| SourceError::Vault)?;
    let app = unsafe { JObject::from_raw(ctx.context().cast()) };
    let result = env.with_local_frame(16, |env| -> jni::errors::Result<Vec<u8>> {
        let loader = env
            .call_method(&app, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
            .l()?;
        let name = env.new_string("io.github.lordduk.reed.android.SourceVault")?;
        let class = env
            .call_method(
                loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&name)],
            )?
            .l()?;
        let data = env.byte_array_from_slice(input)?;
        let response = env
            .call_static_method(
                JClass::from(class),
                if seal { "seal" } else { "open" },
                "([B)[B",
                &[JValue::Object(&data)],
            )
            .and_then(|v| v.l());
        // JNI forbids most calls while an exception is pending. Clear first,
        // then wipe both arrays before the local frame is released.
        if response.is_err() {
            env.exception_clear()?;
        }
        let input_cleanup = wipe(env, &data);
        if input_cleanup.is_err() {
            env.exception_clear()?;
        }
        let output = JByteArray::from(response?);
        let copy = env.convert_byte_array(&output).map(Zeroizing::new);
        if copy.is_err() {
            env.exception_clear()?;
        }
        wipe(env, &output)?;
        input_cleanup?;
        Ok(std::mem::take(&mut *copy?))
    });
    if result.is_err() {
        // Clear exceptions before returning the worker to the runtime. Never log input.
        let _ = env.exception_clear();
    }
    let output = result.map_err(|_| SourceError::Vault)?;
    if output.is_empty() {
        return Err(if seal {
            SourceError::Vault
        } else {
            SourceError::VaultInvalid
        });
    }
    Ok(output)
}

#[cfg(not(any(windows, target_os = "android")))]
pub(super) fn transform(_: &[u8], _: bool) -> Result<Vec<u8>> {
    Err(SourceError::Vault)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn current_user_protection_round_trips_and_rejects_invalid_data() {
        let original = b"synthetic source example";
        let sealed = transform(original, true).unwrap();
        assert_ne!(sealed.as_slice(), original);
        assert_eq!(transform(&sealed, false).unwrap(), original);
        assert!(matches!(
            transform(b"not a credential record", false),
            Err(SourceError::Vault | SourceError::VaultInvalid)
        ));
    }
}
