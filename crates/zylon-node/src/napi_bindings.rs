use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_void},
    ptr,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use zylon_storage::Value;

use crate::bridge::{BridgeError, NativeEngine};

type NapiEnv = *mut c_void;
type NapiValue = *mut c_void;
type NapiCallbackInfo = *mut c_void;
type NapiStatus = i32;
type NapiCallback = unsafe extern "C" fn(NapiEnv, NapiCallbackInfo) -> NapiValue;

const NAPI_OK: NapiStatus = 0;
const NAPI_AUTO_LENGTH: usize = usize::MAX;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleA(lp_module_name: *const i8) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const i8) -> *mut c_void;
}

#[cfg(unix)]
unsafe extern "C" {
    fn dlopen(filename: *const i8, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const i8) -> *mut c_void;
}

struct NapiApi {
    create_function: unsafe extern "C" fn(
        NapiEnv,
        *const i8,
        usize,
        NapiCallback,
        *mut c_void,
        *mut NapiValue,
    ) -> NapiStatus,
    set_named_property:
        unsafe extern "C" fn(NapiEnv, NapiValue, *const i8, NapiValue) -> NapiStatus,
    get_cb_info: unsafe extern "C" fn(
        NapiEnv,
        NapiCallbackInfo,
        *mut usize,
        *mut NapiValue,
        *mut NapiValue,
        *mut *mut c_void,
    ) -> NapiStatus,
    get_value_string_utf8:
        unsafe extern "C" fn(NapiEnv, NapiValue, *mut i8, usize, *mut usize) -> NapiStatus,
    get_value_double: unsafe extern "C" fn(NapiEnv, NapiValue, *mut f64) -> NapiStatus,
    create_double: unsafe extern "C" fn(NapiEnv, f64, *mut NapiValue) -> NapiStatus,
    create_string_utf8:
        unsafe extern "C" fn(NapiEnv, *const i8, usize, *mut NapiValue) -> NapiStatus,
    get_undefined: unsafe extern "C" fn(NapiEnv, *mut NapiValue) -> NapiStatus,
    throw_error: unsafe extern "C" fn(NapiEnv, *const i8, *const i8) -> NapiStatus,
}

unsafe fn load_sym(name: &CStr) -> *mut c_void {
    #[cfg(windows)]
    {
        let module = GetModuleHandleA(ptr::null());
        GetProcAddress(module, name.as_ptr())
    }
    #[cfg(unix)]
    {
        let handle = dlopen(ptr::null(), 1); // RTLD_LAZY
        dlsym(handle, name.as_ptr())
    }
}

fn api() -> &'static NapiApi {
    static API: OnceLock<NapiApi> = OnceLock::new();
    API.get_or_init(|| unsafe {
        NapiApi {
            create_function: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(
                    NapiEnv,
                    *const i8,
                    usize,
                    NapiCallback,
                    *mut c_void,
                    *mut NapiValue,
                ) -> NapiStatus,
            >(load_sym(c"napi_create_function")),
            set_named_property: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(NapiEnv, NapiValue, *const i8, NapiValue) -> NapiStatus,
            >(load_sym(c"napi_set_named_property")),
            get_cb_info: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(
                    NapiEnv,
                    NapiCallbackInfo,
                    *mut usize,
                    *mut NapiValue,
                    *mut NapiValue,
                    *mut *mut c_void,
                ) -> NapiStatus,
            >(load_sym(c"napi_get_cb_info")),
            get_value_string_utf8: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(NapiEnv, NapiValue, *mut i8, usize, *mut usize) -> NapiStatus,
            >(load_sym(c"napi_get_value_string_utf8")),
            get_value_double: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(NapiEnv, NapiValue, *mut f64) -> NapiStatus,
            >(load_sym(c"napi_get_value_double")),
            create_double: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(NapiEnv, f64, *mut NapiValue) -> NapiStatus,
            >(load_sym(c"napi_create_double")),
            create_string_utf8: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(NapiEnv, *const i8, usize, *mut NapiValue) -> NapiStatus,
            >(load_sym(c"napi_create_string_utf8")),
            get_undefined: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(NapiEnv, *mut NapiValue) -> NapiStatus,
            >(load_sym(c"napi_get_undefined")),
            throw_error: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(NapiEnv, *const i8, *const i8) -> NapiStatus,
            >(load_sym(c"napi_throw_error")),
        }
    })
}

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

fn engines() -> &'static Mutex<HashMap<u64, NativeEngine>> {
    static ENGINES: OnceLock<Mutex<HashMap<u64, NativeEngine>>> = OnceLock::new();
    ENGINES.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe fn read_js_string(env: NapiEnv, val: NapiValue) -> Result<String, BridgeError> {
    let mut len: usize = 0;
    let status = (api().get_value_string_utf8)(env, val, ptr::null_mut(), 0, &mut len);
    if status != NAPI_OK {
        return Err(BridgeError::new("INVALID_INPUT", "Expected string argument"));
    }
    let mut buf = vec![0u8; len + 1];
    let mut written: usize = 0;
    let status = (api().get_value_string_utf8)(
        env,
        val,
        buf.as_mut_ptr() as *mut i8,
        buf.len(),
        &mut written,
    );
    if status != NAPI_OK {
        return Err(BridgeError::new("INVALID_INPUT", "Failed to read UTF-8 string"));
    }
    buf.truncate(written);
    String::from_utf8(buf).map_err(|_| BridgeError::new("INVALID_INPUT", "Invalid UTF-8 string"))
}

unsafe fn make_js_string(env: NapiEnv, s: &str) -> NapiValue {
    let mut out: NapiValue = ptr::null_mut();
    (api().create_string_utf8)(env, s.as_ptr() as *const i8, s.len(), &mut out);
    out
}

unsafe fn throw_js_error(env: NapiEnv, err: &BridgeError) -> NapiValue {
    let code = CString::new(err.code).unwrap_or_else(|_| CString::new("ERROR").unwrap());
    let msg = CString::new(err.message.as_str())
        .unwrap_or_else(|_| CString::new("Native ZylonDB error").unwrap());
    (api().throw_error)(env, code.as_ptr(), msg.as_ptr());
    let mut undef: NapiValue = ptr::null_mut();
    (api().get_undefined)(env, &mut undef);
    undef
}

unsafe extern "C" fn js_open_database(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    let mut argc = 2usize;
    let mut argv = [ptr::null_mut(); 2];
    (api().get_cb_info)(
        env,
        info,
        &mut argc,
        argv.as_mut_ptr(),
        ptr::null_mut(),
        ptr::null_mut(),
    );
    if argc < 1 {
        return throw_js_error(env, &BridgeError::new("INVALID_INPUT", "Missing database path"));
    }

    let path = match read_js_string(env, argv[0]) {
        Ok(p) => p,
        Err(err) => return throw_js_error(env, &err),
    };

    let engine = if argc >= 2 {
        match read_js_string(env, argv[1]) {
            Ok(cfg) if !cfg.is_empty() => NativeEngine::open_with_config(&path, &cfg),
            _ => NativeEngine::open(&path),
        }
    } else {
        NativeEngine::open(&path)
    };

    let engine = match engine {
        Ok(e) => e,
        Err(err) => return throw_js_error(env, &err),
    };

    let id = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    engines().lock().expect("engines mutex").insert(id, engine);

    let mut result: NapiValue = ptr::null_mut();
    (api().create_double)(env, id as f64, &mut result);
    result
}

unsafe extern "C" fn js_close_database(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    let mut argc = 1usize;
    let mut argv = [ptr::null_mut(); 1];
    (api().get_cb_info)(
        env,
        info,
        &mut argc,
        argv.as_mut_ptr(),
        ptr::null_mut(),
        ptr::null_mut(),
    );
    if argc < 1 {
        return throw_js_error(env, &BridgeError::new("INVALID_INPUT", "Missing handle"));
    }

    let mut handle_f64 = 0.0;
    if (api().get_value_double)(env, argv[0], &mut handle_f64) != NAPI_OK {
        return throw_js_error(env, &BridgeError::new("INVALID_INPUT", "Invalid handle"));
    }
    let id = handle_f64 as u64;

    if let Some(mut engine) = engines().lock().expect("engines mutex").remove(&id) {
        if let Err(err) = engine.close() {
            return throw_js_error(env, &err);
        }
    }

    let mut undef: NapiValue = ptr::null_mut();
    (api().get_undefined)(env, &mut undef);
    undef
}

unsafe extern "C" fn js_dispatch(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    let mut argc = 3usize;
    let mut argv = [ptr::null_mut(); 3];
    (api().get_cb_info)(
        env,
        info,
        &mut argc,
        argv.as_mut_ptr(),
        ptr::null_mut(),
        ptr::null_mut(),
    );
    if argc < 3 {
        return throw_js_error(
            env,
            &BridgeError::new("INVALID_INPUT", "dispatch requires (handle, op, payloadJson)"),
        );
    }

    let mut handle_f64 = 0.0;
    if (api().get_value_double)(env, argv[0], &mut handle_f64) != NAPI_OK {
        return throw_js_error(env, &BridgeError::new("INVALID_INPUT", "Invalid handle"));
    }
    let id = handle_f64 as u64;

    let op = match read_js_string(env, argv[1]) {
        Ok(s) => s,
        Err(err) => return throw_js_error(env, &err),
    };
    let payload_json = match read_js_string(env, argv[2]) {
        Ok(s) => s,
        Err(err) => return throw_js_error(env, &err),
    };

    let outcome = {
        let mut guard = engines().lock().expect("engines mutex");
        match guard.get_mut(&id) {
            Some(engine) => engine.dispatch(&op, &payload_json),
            None => Err(BridgeError::new("CLOSED", "Database handle is closed")),
        }
    };

    let envelope = match outcome {
        Ok(data_json) => format!("{{\"ok\":true,\"data\":{data_json}}}"),
        Err(err) => format!(
            "{{\"ok\":false,\"code\":{},\"message\":{}}}",
            Value::String(err.code.to_string()).to_json(),
            Value::String(err.message).to_json()
        ),
    };

    make_js_string(env, &envelope)
}

unsafe fn export_fn(env: NapiEnv, exports: NapiValue, name: &CStr, cb: NapiCallback) {
    let mut func: NapiValue = ptr::null_mut();
    (api().create_function)(
        env,
        name.as_ptr(),
        NAPI_AUTO_LENGTH,
        cb,
        ptr::null_mut(),
        &mut func,
    );
    (api().set_named_property)(env, exports, name.as_ptr(), func);
}

#[no_mangle]
/// # Safety
/// `env` and `exports` must be valid Node-API handles provided by the Node.js runtime.
pub unsafe extern "C" fn napi_register_module_v1(
    env: NapiEnv,
    exports: NapiValue,
) -> NapiValue {
    export_fn(env, exports, c"openDatabase", js_open_database);
    export_fn(env, exports, c"closeDatabase", js_close_database);
    export_fn(env, exports, c"dispatch", js_dispatch);
    exports
}
