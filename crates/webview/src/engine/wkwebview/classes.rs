//! The Objective-C classes the web view needs: a delegate that `WebKit` calls back into, and the
//! web view's own class, which sees the keys before the page does.

use std::ffi::c_void;
use std::rc::{Rc, Weak};

use block2::DynBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::NSEvent;
use objc2_foundation::{
    NSData, NSDictionary, NSHTTPURLResponse, NSObject, NSObjectProtocol, NSString, ns_string,
};
use objc2_web_kit::{
    WKFrameInfo, WKMediaCaptureType, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKPermissionDecision, WKScriptMessage, WKScriptMessageHandler,
    WKSecurityOrigin, WKUIDelegate, WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController,
    WKWebView, WKWebViewConfiguration, WKWindowFeatures,
};

use super::Shared;
use crate::engine::keys::chord_of_mac_key;
use crate::engine::serve::{
    Answer, answer_for, is_own_address, navigable, panel_may_open, served_headers,
};
use crate::engine::{Event, Panel};

/// What the delegate knows of the web view it serves.
pub(super) struct DelegateIvars {
    pub shared: Weak<Shared>,
}

define_class!(
    // SAFETY: `NSObject` has no requirements for its subclasses, and the delegate has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VireoWebDelegate"]
    #[ivars = DelegateIvars]
    pub(super) struct Delegate;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the methods have the signatures of the protocol's.
    unsafe impl WKNavigationDelegate for Delegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_policy_for_navigation_action(
            &self,
            _web_view: &WKWebView,
            action: &WKNavigationAction,
            handler: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let uri = address_of(action);
            let allowed = self.shared().is_none_or(|shared| {
                shared
                    .panel
                    .as_ref()
                    .map_or_else(|| navigable(&uri), |panel| panel_may_open(panel, &uri))
            });
            handler.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
            if !allowed && let Some(shared) = self.shared() {
                shared.send(Event::Blocked(uri));
            }
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn web_content_process_did_terminate(&self, _web_view: &WKWebView) {
            if let Some(shared) = self.shared() {
                shared.send(Event::Crashed);
            }
        }
    }

    // SAFETY: the methods have the signatures of the protocol's.
    unsafe impl WKUIDelegate for Delegate {
        // A page that asks for a window of its own gets none: the interface opens a tab for it.
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create_web_view(
            &self,
            _web_view: &WKWebView,
            _configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            if let Some(shared) = self.shared() {
                shared.send(Event::NewWindow(address_of(action)));
            }
            None
        }

        #[unsafe(method(webViewDidClose:))]
        fn web_view_did_close(&self, _web_view: &WKWebView) {
            if let Some(shared) = self.shared() {
                shared.send(Event::CloseRequested);
            }
        }

        // A page gets no access to the camera, the microphone, the location or anything else
        // that asks.
        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn request_media_capture_permission(
            &self,
            _web_view: &WKWebView,
            _origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            _kind: WKMediaCaptureType,
            handler: &DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            handler.call((WKPermissionDecision::Deny,));
        }

        #[unsafe(method(webView:requestDeviceOrientationAndMotionPermissionForOrigin:initiatedByFrame:decisionHandler:))]
        fn request_motion_permission(
            &self,
            _web_view: &WKWebView,
            _origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            handler: &DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            handler.call((WKPermissionDecision::Deny,));
        }
    }

    // SAFETY: the method has the signature of the protocol's.
    unsafe impl WKScriptMessageHandler for Delegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive_script_message(
            &self,
            _controller: &WKUserContentController,
            message: &WKScriptMessage,
        ) {
            let Some(shared) = self.shared() else {
                return;
            };
            // The bridge runs in every document of a panel, so a site the panel was taken to has
            // the handler too. Only the panel's own page speaks for the extension.
            if let Some(panel) = &shared.panel {
                // SAFETY: the message and its frame live through the call.
                let own = unsafe {
                    let frame = message.frameInfo();
                    let origin = frame.securityOrigin();
                    frame.isMainFrame()
                        && is_own_address(
                            panel,
                            &format!("{}://{}/", origin.protocol(), origin.host()),
                        )
                };
                if !own {
                    return;
                }
            }
            // SAFETY: the body of a message is an object that lives through the call.
            let body = unsafe { message.body() };
            if let Ok(text) = body.downcast::<NSString>() {
                shared.send(Event::Message(text.to_string()));
            }
        }
    }

    // SAFETY: the methods have the signatures of the protocol's.
    unsafe impl WKURLSchemeHandler for Delegate {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start_url_scheme_task(
            &self,
            _web_view: &WKWebView,
            task: &ProtocolObject<dyn WKURLSchemeTask>,
        ) {
            self.serve(task);
        }

        // Every answer is given as soon as it is asked for, so none is ever still waiting.
        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop_url_scheme_task(
            &self,
            _web_view: &WKWebView,
            _task: &ProtocolObject<dyn WKURLSchemeTask>,
        ) {
        }
    }

    impl Delegate {
        // What was asked to be watched changed: where the page is, what it is called, whether it
        // is loading and where it can go.
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            key_path: Option<&NSString>,
            object: Option<&AnyObject>,
            _change: Option<&NSDictionary>,
            _context: *mut c_void,
        ) {
            let (Some(key), Some(shared)) = (key_path, self.shared()) else {
                return;
            };
            let Some(web_view) = object.and_then(|object| object.downcast_ref::<WKWebView>())
            else {
                return;
            };
            shared.changed(&key.to_string(), web_view);
        }
    }
);

impl Delegate {
    pub(super) fn new(mtm: MainThreadMarker, shared: Weak<Shared>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars { shared });
        // SAFETY: `NSObject`'s `init` has the signature the message is sent with.
        unsafe { msg_send![super(this), init] }
    }

    fn shared(&self) -> Option<Rc<Shared>> {
        self.ivars().shared.upgrade()
    }

    /// Answers a request of the pretend server of a panel from the folder of its extension.
    fn serve(&self, task: &ProtocolObject<dyn WKURLSchemeTask>) {
        let Some(shared) = self.shared() else {
            return;
        };
        // SAFETY: the task lives through the call, and so does its request.
        let Some(url) = (unsafe { task.request().URL() }) else {
            return;
        };
        let uri = url
            .absoluteString()
            .map(|uri| uri.to_string())
            .unwrap_or_default();
        // A page that is not a panel's has no pretend server.
        let panel: Option<&Panel> = shared.panel.as_ref();
        let answer = panel.map_or(Answer::Refuse, |panel| answer_for(panel, &uri));
        let (status, _) = match answer.status() {
            Some(status) if !matches!(answer, Answer::Pass) => status,
            // What the page may have from the network is not this server's to give.
            _ => (403, "Blocked"),
        };
        let (bytes, headers) = match (&answer, panel) {
            (Answer::Serve { mime, bytes }, Some(panel)) => {
                (bytes.as_slice(), served_headers(panel, mime).to_vec())
            }
            _ => (&[][..], Vec::new()),
        };
        let names: Vec<Retained<NSString>> = headers
            .iter()
            .map(|(name, _)| NSString::from_str(name))
            .collect();
        let values: Vec<Retained<NSString>> = headers
            .iter()
            .map(|(_, value)| NSString::from_str(value))
            .collect();
        let keys: Vec<&NSString> = names.iter().map(|name| &**name).collect();
        let fields = NSDictionary::from_retained_objects(&keys, &values);
        // SAFETY: the response is made with a status, a version and the headers, which is what
        // its initializer takes; the task is told once, in the order it needs.
        unsafe {
            let response = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                NSHTTPURLResponse::alloc(),
                &url,
                isize::try_from(status).unwrap_or(500),
                Some(ns_string!("HTTP/1.1")),
                Some(&fields),
            );
            if let Some(response) = response {
                task.didReceiveResponse(&response);
                task.didReceiveData(&NSData::with_bytes(bytes));
                task.didFinish();
            }
        }
    }
}

/// The address a navigation goes to.
fn address_of(action: &WKNavigationAction) -> String {
    // SAFETY: the action lives through the call, and so does its request.
    unsafe { action.request().URL() }
        .and_then(|url| url.absoluteString())
        .map(|uri| uri.to_string())
        .unwrap_or_default()
}

/// What the web view knows of the page that holds it.
pub(super) struct PageIvars {
    pub shared: Weak<Shared>,
}

define_class!(
    // SAFETY: a subclass of the web view may override these methods, and calls the superclass's
    // where it does not take the event; it has no `Drop`.
    #[unsafe(super(WKWebView))]
    #[thread_kind = MainThreadOnly]
    #[name = "VireoWebView"]
    #[ivars = PageIvars]
    pub(super) struct PageView;

    impl PageView {
        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            // SAFETY: the superclass has this method, with this signature.
            let taken: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if taken && let Some(shared) = self.shared() {
                shared.send(Event::Focus(true));
            }
            taken
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            // SAFETY: as above.
            let given: bool = unsafe { msg_send![super(self), resignFirstResponder] };
            if given && let Some(shared) = self.shared() {
                shared.send(Event::Focus(false));
            }
            given
        }

        // A key of the interface goes to the interface and not to the page.
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if !self.is_the_interfaces(event) {
                // SAFETY: as above.
                unsafe { msg_send![super(self), keyDown: event] }
            }
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            // SAFETY: as above.
            self.is_the_interfaces(event) || unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }
    }
);

impl PageView {
    pub(super) fn new(
        mtm: MainThreadMarker,
        shared: Weak<Shared>,
        frame: objc2_foundation::NSRect,
        configuration: &WKWebViewConfiguration,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(PageIvars { shared });
        // SAFETY: the initializer of the web view, with the arguments it takes.
        unsafe { msg_send![super(this), initWithFrame: frame, configuration: configuration] }
    }

    fn shared(&self) -> Option<Rc<Shared>> {
        self.ivars().shared.upgrade()
    }

    /// Whether `event` is a key that belongs to the interface; if it is, it is sent there.
    fn is_the_interfaces(&self, event: &NSEvent) -> bool {
        let Some(shared) = self.shared() else {
            return false;
        };
        let chord = chord_of_mac_key(event.keyCode(), event.modifierFlags().bits());
        match chord {
            Some(chord) if shared.is_the_interfaces(&chord) => {
                shared.send(Event::Chord(chord));
                true
            }
            _ => false,
        }
    }
}
