use serde_json::{json, Value};
use std::{
    ffi::{c_char, CStr, CString},
    panic::catch_unwind,
    ptr,
};

fn result(value: impl FnOnce() -> Value + std::panic::UnwindSafe) -> *mut c_char {
    catch_unwind(|| CString::new(value().to_string()).ok())
        .ok()
        .flatten()
        .map(CString::into_raw)
        .unwrap_or(ptr::null_mut())
}

/// The caller frees a non-null result once with hub_free.
#[no_mangle]
pub extern "C" fn hub_pet_list() -> *mut c_char {
    result(|| json!(super::discover()))
}

/// # Safety
/// path must be a valid live C string or null. Release the result once with hub_free.
#[no_mangle]
pub unsafe extern "C" fn hub_pet_transfer(path: *const c_char, importing: u8) -> *mut c_char {
    result(|| {
        if path.is_null() || importing > 1 {
            return json!({"error":"无效的角色包请求。"});
        }
        let Ok(path) = unsafe { CStr::from_ptr(path) }.to_str() else {
            return json!({"error":"无效的角色包路径。"});
        };
        match super::transfer(std::path::Path::new(path), importing == 1) {
            Ok(count) => json!({"count":count}),
            Err(msg) => json!({"error":msg}),
        }
    })
}

/// # Safety
/// Both text arguments are live C strings. The bytes are readable for count bytes
/// until return. The caller frees the returned string once with hub_free.
#[no_mangle]
pub unsafe extern "C" fn hub_pet_save(
    name: *const c_char,
    target: *const c_char,
    bytes: *const u8,
    count: usize,
) -> *mut c_char {
    result(|| {
        if name.is_null()
            || target.is_null()
            || bytes.is_null()
            || count == 0
            || count > super::MAX_BYTES
        {
            return json!({"error":"图集为空或超过 16 MiB。"});
        }
        let (name, target, bytes) = unsafe {
            (
                CStr::from_ptr(name).to_string_lossy(),
                CStr::from_ptr(target).to_string_lossy(),
                std::slice::from_raw_parts(bytes, count),
            )
        };
        match super::export(&name, bytes, &target) {
            Ok(pack) => json!({"pack":pack}),
            Err(msg) => json!({"error":msg}),
        }
    })
}

/// # Safety
/// The destination is exclusively writable for capacity bytes during this call.
#[no_mangle]
pub unsafe extern "C" fn hub_pet_atlas(out: *mut u8, capacity: usize) -> usize {
    if out.is_null() {
        return 0;
    }
    catch_unwind(|| {
        let bytes = super::builtin_sheet();
        if bytes.len() > capacity {
            return 0;
        }
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len());
        }
        bytes.len()
    })
    .unwrap_or(0)
}
