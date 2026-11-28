//! Native, inert link cards. The copied URL remains selectable; no embedded webview.
use crate::{
    design::{self, rect},
    links::Link,
};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSRect, NSString};
pub struct LinkCard {
    pub view: Retained<NSView>,
    hero: Retained<NSImageView>,
    title: Retained<NSTextField>,
    description: Retained<NSTextField>,
    site: Retained<NSTextField>,
    url: Retained<NSTextField>,
    has_image: bool,
}
impl LinkCard {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let view = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 100.0, 100.0));
        // Outer panel 26pt, card inset 16pt: 26 - 16 = 10pt.
        design::rounded(
            &view,
            10.0,
            &NSColor::labelColor().colorWithAlphaComponent(0.035),
        );
        let hero = NSImageView::initWithFrame(NSImageView::alloc(mtm), rect(0.0, 0.0, 10.0, 10.0));
        hero.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        let title = design::label("", 19.0, mtm);
        title.setFont(Some(&NSFont::boldSystemFontOfSize(19.0)));
        let description = design::label("", 13.0, mtm);
        let site = design::label("", 12.0, mtm);
        site.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let url = design::label("", 11.0, mtm);
        url.setTextColor(Some(&NSColor::secondaryLabelColor()));
        for label in [&title, &description, &url] {
            label.setSelectable(true);
            label.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
            label.setMaximumNumberOfLines(2);
        }
        description.setMaximumNumberOfLines(3);
        view.addSubview(&hero);
        for label in [&title, &description, &site, &url] {
            view.addSubview(label);
        }
        view.setHidden(true);
        Self {
            view,
            hero,
            title,
            description,
            site,
            url,
            has_image: false,
        }
    }
    pub fn set(&mut self, link: &Link, image: Option<&NSImage>) {
        self.has_image = image.is_some();
        self.hero.setImage(image);
        self.title
            .setStringValue(&NSString::from_str(if link.title.is_empty() {
                "Link preview"
            } else {
                &link.title
            }));
        self.description
            .setStringValue(&NSString::from_str(&link.description));
        self.site
            .setStringValue(&NSString::from_str(if link.site.is_empty() {
                &link.url
            } else {
                &link.site
            }));
        self.url.setStringValue(&NSString::from_str(&link.url));
        self.url
            .setToolTip(Some(&NSString::from_str(&link.final_url)));
    }
    pub fn layout(&self, frame: NSRect) {
        self.view.setFrame(frame);
        let w = frame.size.width;
        let h = frame.size.height;
        let text_h = if self.has_image { h.min(190.0) } else { h };
        self.hero.setHidden(!self.has_image);
        self.hero.setFrame(rect(0.0, text_h, w, h - text_h));
        self.site
            .setFrame(rect(16.0, text_h - 28.0, w - 32.0, 18.0));
        self.title
            .setFrame(rect(16.0, text_h - 80.0, w - 32.0, 48.0));
        self.description
            .setFrame(rect(16.0, text_h - 140.0, w - 32.0, 54.0));
        self.url.setFrame(rect(16.0, 12.0, w - 32.0, 30.0));
    }
}
