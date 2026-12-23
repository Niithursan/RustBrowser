//! How Windows gets what a certificate names while it checks one: its issuer's own
//! certificate, and whether it was revoked. Windows would ask any address itself. It
//! lets a program put a function of its own in place of that for each kind of address,
//! and that function is here. (`CryptInstallOIDFunctionAddress`; what the function is
//! given and gives back is that of `CryptRetrieveObjectByUrl`.)

use std::{
    ffi::{CStr, c_void},
    io, ptr,
    sync::OnceLock,
    time::Duration,
};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, SetLastError},
        Security::Cryptography::{
            CONTEXT_OID_CAPI2_ANY, CONTEXT_OID_CERTIFICATE, CRYPT_BLOB_ARRAY,
            CRYPT_CACHE_ONLY_RETRIEVAL, CRYPT_INSTALL_OID_FUNC_BEFORE_FLAG, CRYPT_INTEGER_BLOB,
            CRYPT_OID_FUNC_ENTRY, CRYPT_RETRIEVE_AUX_INFO, CryptInstallOIDFunctionAddress,
            PFN_FREE_ENCODED_OBJECT_FUNC, SCHEME_OID_RETRIEVE_ENCODED_OBJECTW_FUNC,
            X509_ASN_ENCODING,
        },
    },
    core::{BOOL, PCSTR, PCWSTR},
};

/// Gives what is at an address, at most so many bytes of it and within that time, or
/// `None`. It has to refuse every address that may not be asked.
pub type Retrieve = fn(address: &str, most: usize, wait: Duration) -> Option<Vec<u8>>;

/// The kinds of address that Windows can ask, in its documentation of today or earlier.
/// For any other it has no function either.
const SCHEMES: [&CStr; 7] = [
    c"http", c"https", c"ldap", c"ldaps", c"file", c"ftp", c"gopher",
];

/// The longest address that is read. The longest of those that matter, a question about
/// one certificate, takes a few hundred.
const LONGEST_ADDRESS: usize = 8192;

/// How long to wait if Windows does not say.
const WAIT: Duration = Duration::from_secs(10);

/// What Windows gets in place of an issuer's certificate that is not there, also when it
/// asks only for what was kept, as nothing is: an empty
/// structure, which is no certificate. If it is told that there is nothing, it remembers
/// the address for some seconds and does not ask again. A site chooses the addresses in
/// its certificate and could so mark a person whom another site then recognises. It
/// forgets what it cannot read at once, and the check ends the same.
const NO_ISSUER: [u8; 2] = [0x30, 0];

static RETRIEVE: OnceLock<Retrieve> = OnceLock::new();

/// From now on every check of a certificate in this process gets what the certificate
/// names through `retrieve`, and nothing in any other way. Once for each process.
pub fn retrieve_for_certificates(retrieve: Retrieve) -> io::Result<()> {
    RETRIEVE
        .set(retrieve)
        .map_err(|_| io::Error::from(io::ErrorKind::AlreadyExists))?;
    let functions = SCHEMES.map(|scheme| CRYPT_OID_FUNC_ENTRY {
        pszOID: scheme.as_ptr().cast(),
        pvFuncAddr: retrieve_encoded_object as *mut c_void,
    });
    // SAFETY: `functions` holds as many entries as is said, each with a NUL-terminated
    // name and a function of the type that belongs to this list of functions. Both live
    // as long as the process, as Windows may keep pointers to them. There is no module to
    // keep loaded, because the function is in the program itself.
    let ok = unsafe {
        CryptInstallOIDFunctionAddress(
            ptr::null_mut(),
            X509_ASN_ENCODING,
            SCHEME_OID_RETRIEVE_ENCODED_OBJECTW_FUNC,
            functions.len() as u32,
            functions.as_ptr(),
            CRYPT_INSTALL_OID_FUNC_BEFORE_FLAG,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// What was found, in the form Windows takes it.
struct Found {
    blob: CRYPT_INTEGER_BLOB,
    /// What `blob` points to.
    _bytes: Vec<u8>,
}

/// Called by Windows in place of its own. If it says that there is nothing, Windows
/// tries no other way.
///
/// # Safety
///
/// `address` is NUL-terminated, `auxiliary` is null or points to what it says, and `found`,
/// `free` and `free_context` can be written to.
unsafe extern "system" fn retrieve_encoded_object(
    address: PCWSTR,
    object: PCSTR,
    flags: u32,
    wait: u32,
    found: *mut CRYPT_BLOB_ARRAY,
    free: *mut PFN_FREE_ENCODED_OBJECT_FUNC,
    free_context: *mut *mut c_void,
    _asynchronous: *mut c_void,
    _credentials: *const c_void,
    auxiliary: *const CRYPT_RETRIEVE_AUX_INFO,
) -> BOOL {
    // Nothing is kept from one check to the next but what Windows itself has in memory.
    let file = if flags & CRYPT_CACHE_ONLY_RETRIEVAL != 0 {
        None
    } else {
        // SAFETY: as this function's caller promises.
        let (address, most) = unsafe { (text(address), most(auxiliary)) };
        let wait = match wait {
            0 => WAIT,
            wait => Duration::from_millis(wait.into()),
        };
        let retrieve = RETRIEVE.get();
        address
            .zip(retrieve)
            .and_then(|(address, retrieve)| retrieve(&address, most, wait))
    };
    // Not for a list of withdrawn certificates: whether one that cannot be had counts as
    // empty is for Windows to say. One that a site chose is never asked for, as nobody
    // trusts its issuer.
    // `object` is one of Windows' numbers and points to nothing.
    let is_issuer = object == CONTEXT_OID_CERTIFICATE || object == CONTEXT_OID_CAPI2_ANY;
    let file = file.or_else(|| is_issuer.then(|| NO_ISSUER.to_vec()));
    let length = file.as_ref().map(|file| u32::try_from(file.len()));
    let (Some(mut bytes), Some(Ok(length))) = (file, length) else {
        // SAFETY: sets this thread's last error, which has no conditions.
        unsafe { SetLastError(ERROR_FILE_NOT_FOUND) };
        return 0;
    };
    let kept = Box::into_raw(Box::new(Found {
        blob: CRYPT_INTEGER_BLOB {
            cbData: length,
            pbData: bytes.as_mut_ptr(),
        },
        // Moving it leaves the bytes where they are.
        _bytes: bytes,
    }));
    // SAFETY: the caller promises that these can be written to. `kept` stays until Windows
    // gives it back to `free_found`, and with it all that `found` points to.
    unsafe {
        found.write(CRYPT_BLOB_ARRAY {
            cBlob: 1,
            rgBlob: &raw mut (*kept).blob,
        });
        free.write(Some(free_found));
        free_context.write(kept.cast());
    }
    1
}

/// Called by Windows, once, when it needs what was found no more.
///
/// # Safety
///
/// `kept` is what `retrieve_encoded_object` gave with it.
unsafe extern "system" fn free_found(
    _object: PCSTR,
    _found: *mut CRYPT_BLOB_ARRAY,
    kept: *mut c_void,
) {
    // SAFETY: it came from `Box::into_raw` there and is given back once.
    drop(unsafe { Box::from_raw(kept.cast::<Found>()) });
}

/// # Safety
///
/// `address` is NUL-terminated.
unsafe fn text(address: PCWSTR) -> Option<String> {
    // SAFETY: nothing past the NUL is read, as the first one ends the search.
    let length = (0..LONGEST_ADDRESS).find(|&at| unsafe { *address.add(at) } == 0)?;
    // SAFETY: so many characters were just read there.
    let address = unsafe { std::slice::from_raw_parts(address, length) };
    String::from_utf16(address).ok()
}

/// The most bytes Windows wants, if it says so.
///
/// # Safety
///
/// `auxiliary` is null or points to as much as its first field says.
unsafe fn most(auxiliary: *const CRYPT_RETRIEVE_AUX_INFO) -> usize {
    let end = std::mem::offset_of!(CRYPT_RETRIEVE_AUX_INFO, pPreFetchInfo);
    // SAFETY: the first field is always there, and the other one if it is long enough.
    let most = unsafe {
        if auxiliary.is_null() || ((*auxiliary).cbSize as usize) < end {
            0
        } else {
            (*auxiliary).dwMaxUrlRetrievalByteCount
        }
    };
    if most == 0 { usize::MAX } else { most as usize }
}
