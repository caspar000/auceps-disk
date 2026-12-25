//! The system preview panel, the one Finder shows for the space bar.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, MainThreadMarker, define_class, msg_send};
use objc2_foundation::{NSInteger, NSString, NSURL};
use objc2_quick_look_ui::{QLPreviewItem, QLPreviewPanel, QLPreviewPanelDataSource};

define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = Retained<NSURL>]
    struct Source;

    unsafe impl NSObjectProtocol for Source {}

    unsafe impl QLPreviewPanelDataSource for Source {
        #[unsafe(method(numberOfPreviewItemsInPreviewPanel:))]
        fn count(&self, _panel: Option<&QLPreviewPanel>) -> NSInteger {
            1
        }

        #[unsafe(method_id(previewPanel:previewItemAtIndex:))]
        fn item(&self, _panel: Option<&QLPreviewPanel>, _index: NSInteger) -> Option<Retained<ProtocolObject<dyn QLPreviewItem>>> {
            Some(ProtocolObject::from_retained(self.ivars().clone()))
        }
    }
);

thread_local! {
    // The panel doesn't keep its source alive.
    static SOURCE: RefCell<Option<Retained<Source>>> = const { RefCell::new(None) };
}

pub fn toggle(path: &str) {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let Some(panel) = (unsafe { QLPreviewPanel::sharedPreviewPanel(main) }) else {
        return;
    };
    if panel.isVisible() {
        panel.orderOut(None);
        return;
    }
    if !path.starts_with('/') {
        return;
    }
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    let source = Source::alloc().set_ivars(url);
    let source: Retained<Source> = unsafe { msg_send![super(source), init] };
    // An empty panel refuses to open, so it needs its source first.
    unsafe {
        panel.setDataSource(Some(ProtocolObject::from_ref(&*source)));
        panel.reloadData();
    }
    panel.makeKeyAndOrderFront(None);
    SOURCE.with(|s| *s.borrow_mut() = Some(source));
}
