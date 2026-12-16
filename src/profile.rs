use std::cell::RefCell;
use std::ffi::{CStr, c_char};

use flecs_ecs::core::ecs_os_api;
use tracy_client::{Client, Span};

struct Zone {
    name: String,
    span: Option<Span>,
}

thread_local! {
    static ZONES: RefCell<Vec<Zone>> = const { RefCell::new(Vec::new()) };
}

pub fn start() {
    Client::start();
    let hooked = ecs_os_api::try_add_init_hook(Box::new(|api| {
        api.perf_trace_push_ = Some(push);
        api.perf_trace_pop_ = Some(pop);
    }));
    if let Err(e) = hooked {
        log::warn!("Tracy gets no flecs system zones: {e}");
    }
}

pub fn system_name() -> Option<String> {
    ZONES.with_borrow(|zones| zones.last().map(|zone| zone.name.clone()))
}

unsafe extern "C-unwind" fn push(file: *const c_char, line: usize, name: *const c_char) {
    let name = unsafe { text(name) };
    let span = Client::is_connected().then(|| {
        let file = unsafe { text(file) };
        Client::start().span_alloc(Some(&name), "", &file, line as u32, 0)
    });
    ZONES.with_borrow_mut(|zones| zones.push(Zone { name, span }));
}

unsafe extern "C-unwind" fn pop(_file: *const c_char, _line: usize, _name: *const c_char) {
    ZONES.with_borrow_mut(|zones| zones.pop());
}

unsafe fn text(pointer: *const c_char) -> String {
    if pointer.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned()
}
