//! The launch context of an application: a `GAppLaunchContext` that hands GIO the activation token of the gesture.
//!
//! GIO asks the context for a startup-notification ID when the entry says `StartupNotify=true`, and uses the answer both for
//! the `DESKTOP_STARTUP_ID` of an `Exec` launch and for the platform data (`desktop-startup-id`, `activation-token`) of a
//! D-Bus activation. gio-rs cannot subclass the context, so the one virtual function this needs is set here.

use std::cell::RefCell;

use gio::glib;
use gio::glib::subclass::prelude::*;
use gio::glib::translate::IntoGlibPtr;
use gio::prelude::*;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct LaunchContext {
        /// The token of the gesture, when there is one.
        pub token: RefCell<Option<String>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LaunchContext {
        const NAME: &'static str = "BinguxLaunchContext";
        type Type = super::LaunchContext;
        type ParentType = gio::AppLaunchContext;
    }

    impl ObjectImpl for LaunchContext {}
}

glib::wrapper! {
    pub struct LaunchContext(ObjectSubclass<imp::LaunchContext>) @extends gio::AppLaunchContext;
}

// SAFETY: `get_startup_notify_id` is the only virtual function replaced, and `startup_notify_id` below has the signature GIO
// calls it with. The parent class is initialised first, as every subclass does.
unsafe impl IsSubclassable<imp::LaunchContext> for gio::AppLaunchContext {
    fn class_init(class: &mut glib::Class<Self>) {
        Self::parent_class_init::<imp::LaunchContext>(class);
        let klass = class.as_mut();
        klass.get_startup_notify_id = Some(startup_notify_id);
    }
}

unsafe extern "C" fn startup_notify_id(
    context: *mut gio::ffi::GAppLaunchContext,
    _info: *mut gio::ffi::GAppInfo,
    _files: *mut glib::ffi::GList,
) -> *mut libc::c_char {
    // SAFETY: GIO passes the instance this class function was installed for, which is a `LaunchContext`.
    let instance = unsafe { &*(context as *mut <imp::LaunchContext as ObjectSubclass>::Instance) };
    instance
        .imp()
        .token
        .borrow()
        .as_deref()
        .map_or(std::ptr::null_mut(), |token| {
            glib::GString::from(token).into_glib_ptr()
        })
}

impl LaunchContext {
    /// A context for one launch. Shells and user managers are long-lived: only the explicit per-gesture token belongs to this
    /// launch, so inherited startup state is not reused.
    pub fn new(token: Option<&str>) -> Self {
        let context: Self = glib::Object::new();
        let token = token.filter(|token| !token.is_empty());
        *context.imp().token.borrow_mut() = token.map(str::to_owned);
        context.unsetenv("XDG_ACTIVATION_TOKEN");
        context.unsetenv("DESKTOP_STARTUP_ID");
        if let Some(token) = token {
            context.setenv("XDG_ACTIVATION_TOKEN", token);
        }
        context
    }
}
