// SPDX-License-Identifier: GPL-3.0-or-later
//! The four tabs: Favorites, Recents, Contacts and Keypad.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib, graphene, gsk, pango};
use gtk4 as gtk;
use libadwaita as adw;
use omatel_contacts::{number, Contact};

use crate::app::{build_dialpad, Ui};
use crate::util;

const AVATAR_SIZE: i32 = 40;
const AVATAR_COLOR_COUNT: usize = 14;
const AVATAR_PALETTE: [(f32, f32, f32); AVATAR_COLOR_COUNT] = [
    (
        0x35 as f32 / 255.0,
        0x84 as f32 / 255.0,
        0xe4 as f32 / 255.0,
    ),
    (
        0x2e as f32 / 255.0,
        0xc2 as f32 / 255.0,
        0x7e as f32 / 255.0,
    ),
    (
        0xe5 as f32 / 255.0,
        0xa5 as f32 / 255.0,
        0x0a as f32 / 255.0,
    ),
    (
        0xff as f32 / 255.0,
        0x78 as f32 / 255.0,
        0x00 as f32 / 255.0,
    ),
    (
        0xe0 as f32 / 255.0,
        0x1b as f32 / 255.0,
        0x24 as f32 / 255.0,
    ),
    (
        0x91 as f32 / 255.0,
        0x41 as f32 / 255.0,
        0xac as f32 / 255.0,
    ),
    (
        0x63 as f32 / 255.0,
        0x45 as f32 / 255.0,
        0x2c as f32 / 255.0,
    ),
    (
        0x1c as f32 / 255.0,
        0x71 as f32 / 255.0,
        0xd8 as f32 / 255.0,
    ),
    (
        0x26 as f32 / 255.0,
        0xa2 as f32 / 255.0,
        0x69 as f32 / 255.0,
    ),
    (
        0xc6 as f32 / 255.0,
        0x46 as f32 / 255.0,
        0x00 as f32 / 255.0,
    ),
    (
        0xa5 as f32 / 255.0,
        0x1d as f32 / 255.0,
        0x2d as f32 / 255.0,
    ),
    (
        0x81 as f32 / 255.0,
        0x3d as f32 / 255.0,
        0x9c as f32 / 255.0,
    ),
    (
        0x86 as f32 / 255.0,
        0x5e as f32 / 255.0,
        0x3c as f32 / 255.0,
    ),
    (
        0x21 as f32 / 255.0,
        0x90 as f32 / 255.0,
        0xa4 as f32 / 255.0,
    ),
];

mod avatar_imp {
    use super::*;

    #[derive(Default)]
    pub struct InitialsAvatar {
        pub initials: RefCell<String>,
        pub color_idx: Cell<u8>,
        pub layout: RefCell<Option<pango::Layout>>,
        pub text_size: Cell<(i32, i32)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for InitialsAvatar {
        const NAME: &'static str = "OmaphoneInitialsAvatar";
        type Type = super::InitialsAvatar;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for InitialsAvatar {}

    impl WidgetImpl for InitialsAvatar {
        fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            (AVATAR_SIZE, AVATAR_SIZE, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let size = AVATAR_SIZE as f32;
            let bounds = graphene::Rect::new(0.0, 0.0, size, size);
            let rounded = gsk::RoundedRect::from_rect(bounds, size * 0.5);
            let (r, g, b) = AVATAR_PALETTE[usize::from(self.color_idx.get()) % AVATAR_COLOR_COUNT];
            snapshot.push_rounded_clip(&rounded);
            snapshot.append_color(&gdk::RGBA::new(r, g, b, 1.0), &bounds);
            snapshot.pop();

            let mut slot = self.layout.borrow_mut();
            let layout = slot.get_or_insert_with(|| {
                let l = self
                    .obj()
                    .create_pango_layout(Some(&self.initials.borrow()));
                let mut desc = pango::FontDescription::new();
                desc.set_weight(pango::Weight::Bold);
                desc.set_absolute_size(15.0 * f64::from(pango::SCALE));
                l.set_font_description(Some(&desc));
                self.text_size.set(l.pixel_size());
                l
            });
            let (tw, th) = self.text_size.get();
            let x = (size - tw as f32) * 0.5;
            let y = (size - th as f32) * 0.5;
            snapshot.save();
            snapshot.translate(&graphene::Point::new(x, y));
            snapshot.append_layout(layout, &gdk::RGBA::WHITE);
            snapshot.restore();
        }
    }
}

glib::wrapper! {
    pub struct InitialsAvatar(ObjectSubclass<avatar_imp::InitialsAvatar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl InitialsAvatar {
    pub fn new() -> Self {
        let obj: Self = glib::Object::new();
        obj.set_valign(gtk::Align::Center);
        obj.set_halign(gtk::Align::Center);
        obj.set_can_target(false);
        obj
    }

    pub fn set_initials_and_color(&self, initials: &str, color_idx: u8) {
        let imp = self.imp();
        let mut dirty = false;
        if *imp.initials.borrow() != initials {
            *imp.initials.borrow_mut() = initials.to_owned();
            if let Some(layout) = imp.layout.borrow().as_ref() {
                layout.set_text(initials);
                imp.text_size.set(layout.pixel_size());
            }
            dirty = true;
        }
        if imp.color_idx.get() != color_idx {
            imp.color_idx.set(color_idx);
            dirty = true;
        }
        if dirty {
            self.queue_draw();
        }
    }
}

/// Compute 1-2 uppercase initials matching AdwAvatar's display style without
/// invoking Pango or GTK CSS re-matching on every recycled list row.
pub fn contact_initials(name: &str) -> String {
    let mut words = name.split_whitespace();
    let Some(first) = words.next() else {
        return "?".to_string();
    };
    let mut out = String::new();
    if let Some(ch) = first.chars().next() {
        for u in ch.to_uppercase() {
            out.push(u);
        }
    }
    if let Some(last) = words.last() {
        if let Some(ch) = last.chars().next() {
            for u in ch.to_uppercase() {
                out.push(u);
            }
        }
    }
    if out.is_empty() {
        "?".to_string()
    } else {
        out
    }
}

/// Deterministic avatar color index in `0..14` for a contact name.
pub fn avatar_color_index(name: &str) -> u8 {
    let mut hash: u32 = 5381;
    for b in name.bytes() {
        hash = hash.wrapping_mul(33).wrapping_add(u32::from(b));
    }
    (hash as usize % AVATAR_COLOR_COUNT) as u8
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactListItem {
    Contact {
        uid: String,
        name: String,
        initials: String,
        color_idx: u8,
        subtitle: Option<String>,
        starred: bool,
        header: Option<char>,
        first_in_list: bool,
        last_in_list: bool,
    },
    ImportFooter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentsListItem {
    pub raw_number: String,
    pub title: String,
    pub subtitle: String,
    pub icon: &'static str,
    pub warn: bool,
    pub first_in_list: bool,
    pub last_in_list: bool,
}

/// Build the virtualized model items and parallel UID list for the Contacts tab.
pub fn build_contact_items(
    contacts: &[&Contact],
    query: &str,
    region: &str,
) -> (Vec<ContactListItem>, Vec<String>) {
    let show_headers = query.is_empty();
    let total = contacts.len();
    let mut items = Vec::with_capacity(total + usize::from(show_headers && total > 0));
    let mut uids = Vec::with_capacity(total);
    let mut last_letter: Option<char> = None;

    for (idx, c) in contacts.iter().enumerate() {
        let name = c.display_name();
        let letter = name
            .chars()
            .next()
            .map(|ch| ch.to_uppercase().next().unwrap_or(ch))
            .unwrap_or('#');
        let header = if show_headers && last_letter != Some(letter) {
            last_letter = Some(letter);
            Some(letter)
        } else {
            None
        };
        let initials = contact_initials(&name);
        let color_idx = avatar_color_index(&name);
        let subtitle = c.phones.first().map(|p| number::display(&p.number, region));
        uids.push(c.uid.clone());
        items.push(ContactListItem::Contact {
            uid: c.uid.clone(),
            name,
            initials,
            color_idx,
            subtitle,
            starred: c.starred(),
            header,
            first_in_list: idx == 0,
            last_in_list: idx + 1 == total,
        });
    }

    if show_headers && total > 0 {
        items.push(ContactListItem::ImportFooter);
    }

    (items, uids)
}

struct ContactRowWidgets {
    header_box: gtk::Box,
    header_label: gtk::Label,
    card_row: gtk::Box,
    avatar: InitialsAvatar,
    title: gtk::Label,
    subtitle: gtk::Label,
    star: gtk::Image,
    import_button: gtk::Button,
}

impl ContactRowWidgets {
    fn from_root(root: &gtk::Widget) -> Option<Self> {
        let header_box = root.first_child()?.downcast::<gtk::Box>().ok()?;
        let header_label = header_box.first_child()?.downcast::<gtk::Label>().ok()?;
        let card_row = header_box.next_sibling()?.downcast::<gtk::Box>().ok()?;
        let avatar = card_row.first_child()?.downcast::<InitialsAvatar>().ok()?;
        let text_box = avatar.next_sibling()?.downcast::<gtk::Box>().ok()?;
        let title = text_box.first_child()?.downcast::<gtk::Label>().ok()?;
        let subtitle = title.next_sibling()?.downcast::<gtk::Label>().ok()?;
        let star = text_box.next_sibling()?.downcast::<gtk::Image>().ok()?;
        let import_button = card_row.next_sibling()?.downcast::<gtk::Button>().ok()?;
        Some(Self {
            header_box,
            header_label,
            card_row,
            avatar,
            title,
            subtitle,
            star,
            import_button,
        })
    }
}

struct RecentsRowWidgets {
    card_row: gtk::Box,
    icon: gtk::Image,
    title: gtk::Label,
    subtitle: gtk::Label,
}

impl RecentsRowWidgets {
    fn from_root(root: &gtk::Widget) -> Option<Self> {
        let card_row = root.downcast_ref::<gtk::Box>()?.clone();
        let icon = card_row.first_child()?.downcast::<gtk::Image>().ok()?;
        let text_box = icon.next_sibling()?.downcast::<gtk::Box>().ok()?;
        let title = text_box.first_child()?.downcast::<gtk::Label>().ok()?;
        let subtitle = title.next_sibling()?.downcast::<gtk::Label>().ok()?;
        Some(Self {
            card_row,
            icon,
            title,
            subtitle,
        })
    }
}

fn set_css_class(widget: &impl IsA<gtk::Widget>, class: &str, active: bool) {
    if active != widget.has_css_class(class) {
        if active {
            widget.add_css_class(class);
        } else {
            widget.remove_css_class(class);
        }
    }
}

fn set_visible_if_changed(widget: &impl IsA<gtk::Widget>, visible: bool) {
    if widget.is_visible() != visible {
        widget.set_visible(visible);
    }
}

/// Build the virtualized Contacts `gtk::ListView` backed by `store`.
/// Kept as the direct child of `gtk::ScrolledWindow` so GTK only allocates
/// widgets for the rows visible in the viewport.
pub fn build_contacts_list_view(store: &gio::ListStore) -> gtk::ListView {
    // spelling: kept (GTK4 API name)
    let factory = gtk::SignalListItemFactory::new(); // spelling: kept

    factory.connect_setup(|_, obj| {
        let Some(list_item) = obj.downcast_ref::<gtk::ListItem>() else {
            return;
        };

        let header_label = gtk::Label::builder()
            .xalign(0.0)
            .margin_start(12)
            .margin_top(6)
            .margin_bottom(6)
            .can_target(false)
            .css_classes(["heading", "dim-label"])
            .build();
        let header_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .can_target(false)
            .css_classes(["contact-header-row"])
            .build();
        header_box.append(&header_label);

        let avatar_w = InitialsAvatar::new();
        let title = gtk::Label::builder()
            .xalign(0.0)
            .single_line_mode(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .can_target(false)
            .css_classes(["title"])
            .build();
        let subtitle = gtk::Label::builder()
            .xalign(0.0)
            .single_line_mode(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .can_target(false)
            .css_classes(["subtitle", "dim-label", "caption"])
            .build();
        let text_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .can_target(false)
            .build();
        text_box.append(&title);
        text_box.append(&subtitle);

        let star = gtk::Image::builder()
            .icon_name("starred-symbolic")
            .valign(gtk::Align::Center)
            .can_target(false)
            .build();

        let card_row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .can_target(false)
            .css_classes(["contact-card-row"])
            .build();
        card_row.append(&avatar_w);
        card_row.append(&text_box);
        card_row.append(&star);

        let import_button = gtk::Button::builder()
            .label("Import contacts…")
            .css_classes(["pill"])
            .halign(gtk::Align::Center)
            .margin_top(18)
            .margin_bottom(6)
            .action_name("app.import-vcf")
            .build();

        let col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(0)
            .margin_start(12)
            .margin_end(12)
            .build();
        col.append(&header_box);
        col.append(&card_row);
        col.append(&import_button);

        list_item.set_child(Some(&col));
    });

    factory.connect_bind(|_, obj| {
        let Some(list_item) = obj.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(item_obj) = list_item
            .item()
            .and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok())
        else {
            return;
        };
        let Some(w) = list_item
            .child()
            .and_then(|c| ContactRowWidgets::from_root(&c))
        else {
            return;
        };

        let entry = item_obj.borrow::<ContactListItem>();
        match &*entry {
            ContactListItem::Contact {
                name,
                initials,
                color_idx,
                subtitle,
                starred,
                header,
                first_in_list,
                last_in_list,
                ..
            } => {
                list_item.set_activatable(true);
                list_item.set_focusable(true);
                set_visible_if_changed(&w.import_button, false);
                set_visible_if_changed(&w.card_row, true);

                if let Some(letter) = header {
                    let mut buf = [0u8; 4];
                    w.header_label.set_text(letter.encode_utf8(&mut buf));
                    set_visible_if_changed(&w.header_box, true);
                } else {
                    set_visible_if_changed(&w.header_box, false);
                }

                set_css_class(&w.header_box, "first", *first_in_list && header.is_some());
                set_css_class(&w.card_row, "first", *first_in_list && header.is_none());
                set_css_class(&w.card_row, "last", *last_in_list);

                w.avatar.set_initials_and_color(initials, *color_idx);
                w.title.set_text(name);
                if let Some(sub) = subtitle {
                    w.subtitle.set_text(sub);
                    set_visible_if_changed(&w.subtitle, true);
                } else {
                    if !w.subtitle.text().is_empty() {
                        w.subtitle.set_text("");
                    }
                    set_visible_if_changed(&w.subtitle, false);
                }
                set_visible_if_changed(&w.star, *starred);
            }
            ContactListItem::ImportFooter => {
                list_item.set_activatable(false);
                list_item.set_focusable(false);
                set_visible_if_changed(&w.header_box, false);
                set_visible_if_changed(&w.card_row, false);
                set_visible_if_changed(&w.import_button, true);
            }
        }
    });

    let selection = gtk::NoSelection::new(Some(store.clone()));
    gtk::ListView::builder()
        .model(&selection)
        .factory(&factory)
        .single_click_activate(true)
        .css_classes(["contacts-listview"])
        .build()
}

fn wire_recents_list_view(ui: &Rc<Ui>) {
    // spelling: kept (GTK4 API name)
    let factory = gtk::SignalListItemFactory::new(); // spelling: kept
    let bound_numbers: Rc<RefCell<HashMap<usize, Rc<RefCell<String>>>>> =
        Rc::new(RefCell::new(HashMap::new()));

    let ui_setup = ui.clone();
    let numbers_setup = bound_numbers.clone();
    factory.connect_setup(move |_, obj| {
        let Some(list_item) = obj.downcast_ref::<gtk::ListItem>() else {
            return;
        };

        let icon = gtk::Image::builder()
            .valign(gtk::Align::Center)
            .can_target(false)
            .build();
        let title = gtk::Label::builder()
            .xalign(0.0)
            .single_line_mode(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .can_target(false)
            .css_classes(["title"])
            .build();
        let subtitle = gtk::Label::builder()
            .xalign(0.0)
            .single_line_mode(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .can_target(false)
            .css_classes(["subtitle", "dim-label", "caption"])
            .build();
        let text_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .can_target(false)
            .build();
        text_box.append(&title);
        text_box.append(&subtitle);

        let call_button = icon_button("call-start-symbolic", "Call back");
        let bound_number = Rc::new(RefCell::new(String::new()));
        let ui_dial = ui_setup.clone();
        let num_click = bound_number.clone();
        call_button.connect_clicked(move |_| {
            let n = num_click.borrow().clone();
            if !n.is_empty() {
                ui_dial.dial(&n);
            }
        });
        numbers_setup
            .borrow_mut()
            .insert(list_item.as_ptr() as usize, bound_number);

        let card_row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .margin_start(12)
            .margin_end(12)
            .css_classes(["contact-card-row"])
            .build();
        card_row.append(&icon);
        card_row.append(&text_box);
        card_row.append(&call_button);

        list_item.set_child(Some(&card_row));
    });

    let numbers_bind = bound_numbers.clone();
    factory.connect_bind(move |_, obj| {
        let Some(list_item) = obj.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(item_obj) = list_item
            .item()
            .and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok())
        else {
            return;
        };
        let Some(w) = list_item
            .child()
            .and_then(|c| RecentsRowWidgets::from_root(&c))
        else {
            return;
        };

        let entry = item_obj.borrow::<RecentsListItem>();
        w.icon.set_icon_name(Some(entry.icon));
        set_css_class(&w.icon, "missed", entry.warn);
        set_css_class(&w.card_row, "first", entry.first_in_list);
        set_css_class(&w.card_row, "last", entry.last_in_list);
        w.title.set_text(&entry.title);
        w.subtitle.set_text(&entry.subtitle);
        if let Some(slot) = numbers_bind.borrow().get(&(list_item.as_ptr() as usize)) {
            *slot.borrow_mut() = entry.raw_number.clone();
        }
    });

    factory.connect_teardown(move |_, obj| {
        if let Some(list_item) = obj.downcast_ref::<gtk::ListItem>() {
            bound_numbers
                .borrow_mut()
                .remove(&(list_item.as_ptr() as usize));
        }
    });

    let selection = gtk::NoSelection::new(Some(ui.recents_store.clone()));
    ui.recents_view.set_model(Some(&selection));
    ui.recents_view.set_factory(Some(&factory));

    let ui_act = ui.clone();
    ui.recents_view.connect_activate(move |_, pos| {
        let Some(obj) = ui_act
            .recents_store
            .item(pos)
            .and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok())
        else {
            return;
        };
        let num = obj.borrow::<RecentsListItem>().raw_number.clone();
        ui_act.show_details(&num);
    });
}

/// A list page: a scrolled, clamped column.
pub fn scrolled_column(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let clamp = adw::Clamp::builder()
        .maximum_size(600)
        .child(child)
        .margin_start(12)
        .margin_end(12)
        .margin_top(12)
        .margin_bottom(12)
        .build();
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .vexpand(true)
        .build()
}

pub fn avatar(name: Option<&str>, size: i32) -> adw::Avatar {
    adw::Avatar::new(size, name, name.is_some())
}

pub fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tooltip)
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .width_request(48)
        .height_request(48)
        .build()
}

pub fn clear_box(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

pub fn clear_list(l: &gtk::ListBox) {
    l.remove_all();
}

impl Ui {
    pub fn build_tabs(self: &Rc<Self>) {
        // Favorites
        let fav = scrolled_column(&self.favorites);
        self.views
            .add_titled_with_icon(&fav, Some("favorites"), "Favorites", "starred-symbolic");
        // Recents (virtualized ListView inside ClampScrollable + ScrolledWindow)
        wire_recents_list_view(self);
        let recents_clamp = adw::ClampScrollable::builder()
            .maximum_size(624)
            .child(&self.recents_view)
            .build();
        let recents_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&recents_clamp)
            .vexpand(true)
            .build();
        let recents_empty = adw::StatusPage::builder()
            .icon_name("document-open-recent-symbolic")
            .title("No calls yet")
            .description("Calls you make and receive show here.")
            .vexpand(true)
            .build();
        self.recents_stack.add_named(&recents_scroll, Some("list"));
        self.recents_stack.add_named(&recents_empty, Some("empty"));
        self.recents_stack.set_vexpand(true);
        self.views.add_titled_with_icon(
            &self.recents_stack,
            Some("recents"),
            "Recents",
            "document-open-recent-symbolic",
        );
        // Contacts
        let contacts = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let search_clamp = adw::Clamp::builder()
            .maximum_size(600)
            .child(&self.contacts_search)
            .margin_start(12)
            .margin_end(12)
            .margin_top(8)
            .build();
        contacts.append(&search_clamp);
        // ClampScrollable forwards GtkScrollable straight to ListView so GTK4
        // only materializes rows visible in the viewport while centering on
        // wide windows without allocating an AdwClamp per row.
        let contacts_clamp = adw::ClampScrollable::builder()
            .maximum_size(624)
            .child(&self.contacts_view)
            .build();
        let contacts_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&contacts_clamp)
            .vexpand(true)
            .build();
        self.contacts_stack
            .add_named(&contacts_scroll, Some("list"));
        self.contacts_stack
            .add_named(&self.contacts_empty, Some("empty"));
        self.contacts_stack.set_vexpand(true);
        contacts.append(&self.contacts_stack);
        let ui = self.clone();
        self.contacts_view.connect_activate(move |_, pos| {
            let Some(obj) = ui
                .contacts_store
                .item(pos)
                .and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok())
            else {
                return;
            };
            let uid = match &*obj.borrow::<ContactListItem>() {
                ContactListItem::Contact { uid, .. } => Some(uid.clone()),
                ContactListItem::ImportFooter => None,
            };
            if let Some(uid) = uid {
                ui.show_contact(&uid);
            }
        });
        self.views.add_titled_with_icon(
            &contacts,
            Some("contacts"),
            "Contacts",
            "avatar-default-symbolic",
        );
        let ui = self.clone();
        self.contacts_search
            .connect_search_changed(move |_| ui.refresh_contacts());
        // Keypad
        let keypad = self.build_keypad();
        self.views.add_titled_with_icon(
            &keypad,
            Some("keypad"),
            "Keypad",
            "input-dialpad-symbolic",
        );
    }

    fn build_keypad(self: &Rc<Self>) -> gtk::Box {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 8);
        page.set_margin_start(12);
        page.set_margin_end(12);
        page.set_margin_top(8);
        page.set_margin_bottom(12);

        let warn = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        warn.add_css_class("emergency-banner");
        let icon = gtk::Image::from_icon_name("dialog-warning-symbolic");
        icon.set_valign(gtk::Align::Start);
        let text = gtk::Label::builder()
            .label(omatel_api::EMERGENCY_WARNING)
            .wrap(true)
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["caption"])
            .build();
        warn.append(&icon);
        warn.append(&text);
        page.append(&warn);

        let sugg = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&self.suggestions)
            .vexpand(true)
            .propagate_natural_height(false)
            .build();
        page.append(&sugg);
        page.append(&self.display);

        let ui = self.clone();
        let pad = build_dialpad(Rc::new(move |d| ui.press_key(d)), true);
        page.append(&pad);

        let bottom = gtk::CenterBox::new();
        bottom.set_margin_top(8);
        bottom.set_center_widget(Some(&self.call_button));
        let back = gtk::Button::builder()
            .icon_name("edit-clear-symbolic")
            .tooltip_text("Delete")
            .css_classes(["flat", "circular"])
            .width_request(64)
            .height_request(64)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .build();
        let back_wrap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        back_wrap.set_width_request(88);
        back_wrap.set_halign(gtk::Align::Center);
        back_wrap.append(&back);
        bottom.set_end_widget(Some(&back_wrap));
        let left = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        left.set_width_request(88);
        bottom.set_start_widget(Some(&left));
        page.append(&bottom);

        let long = Rc::new(std::cell::Cell::new(false));
        let g = gtk::GestureLongPress::new();
        g.set_propagation_phase(gtk::PropagationPhase::Capture);
        let ui = self.clone();
        let l = long.clone();
        g.connect_pressed(move |_, _, _| {
            l.set(true);
            ui.set_dial_text("");
        });
        back.add_controller(g);
        let ui = self.clone();
        back.connect_clicked(move |_| {
            if long.replace(false) {
                return;
            }
            let mut t = ui.dial_text.borrow().clone();
            t.pop();
            ui.set_dial_text(&t);
        });
        let ui = self.clone();
        self.call_button.connect_clicked(move |_| {
            let t = ui.dial_text.borrow().clone();
            ui.dial(&t);
        });
        page
    }

    pub fn press_key(self: &Rc<Self>, d: char) {
        let mut t = self.dial_text.borrow().clone();
        if t.len() < 64 {
            t.push(d);
        }
        self.set_dial_text(&t);
    }

    pub fn set_dial_text(self: &Rc<Self>, text: &str) {
        *self.dial_text.borrow_mut() = text.to_string();
        let (main, post) = number::dial_part(text);
        // Format only a number that looks complete (ten digits, or an
        // international one), so "55501" isn't shown as "+1 55501".
        let digits = main.chars().filter(char::is_ascii_digit).count();
        let complete = digits >= 10 || (main.starts_with('+') && digits >= 8);
        let shown = if post.is_empty() && complete && number::to_e164(main, &self.region).is_some()
        {
            number::display(main, &self.region)
        } else {
            text.to_string()
        };
        self.display.set_text(&shown);
        self.display.set_css_classes(if shown.chars().count() > 16 {
            &["dial-display", "dial-display-small"]
        } else {
            &["dial-display"]
        });
        self.update_suggestions();
    }

    pub fn update_suggestions(self: &Rc<Self>) {
        clear_list(&self.suggestions);
        let digits = self.dial_text.borrow().clone();
        let found = self.book.borrow().smart_dial(&digits, 4);
        self.suggestions.set_visible(!found.is_empty());
        for s in found {
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&s.name).as_str())
                .subtitle(format!(
                    "{} · {}",
                    s.kind.label(),
                    number::display(&s.number, &self.region)
                ))
                .activatable(true)
                .build();
            row.add_prefix(&avatar(Some(&s.name), 36));
            let call = icon_button("call-start-symbolic", "Call");
            let ui = self.clone();
            let n = s.number.clone();
            call.connect_clicked(move |_| ui.dial(&n));
            row.add_suffix(&call);
            let ui = self.clone();
            let n = s.number.clone();
            row.connect_activated(move |_| ui.set_dial_text(&number::sanitize_dial_string(&n)));
            self.suggestions.append(&row);
        }
    }

    pub fn update_missed_badge(&self) {
        let missed = self
            .log
            .as_ref()
            .and_then(|l| l.unseen_missed().ok())
            .unwrap_or(0);
        if let Some(child) = self.views.child_by_name("recents") {
            let page = self.views.page(&child);
            page.set_badge_number(missed as u32);
            page.set_needs_attention(missed > 0);
        }
    }

    pub fn refresh_favorites(self: &Rc<Self>) {
        clear_box(&self.favorites);
        let book = self.book.borrow();
        let mut starred = book.starred();
        if let Some(log) = &self.log {
            if let Ok(order) = log.favorites_order() {
                starred
                    .sort_by_key(|c| order.iter().position(|u| *u == c.uid).unwrap_or(usize::MAX));
            }
        }
        if !starred.is_empty() {
            self.favorites.append(
                &gtk::Label::builder()
                    .label("Favorites")
                    .xalign(0.0)
                    .css_classes(["heading"])
                    .build(),
            );
            let flow = gtk::FlowBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .max_children_per_line(3)
                .min_children_per_line(3)
                .homogeneous(true)
                .row_spacing(6)
                .column_spacing(6)
                .build();
            for c in starred {
                let v = gtk::Box::new(gtk::Orientation::Vertical, 6);
                v.append(&avatar(Some(&c.display_name()), 64));
                v.append(
                    &gtk::Label::builder()
                        .label(c.display_name())
                        .ellipsize(gtk::pango::EllipsizeMode::End)
                        .max_width_chars(10)
                        .build(),
                );
                let tile = gtk::Button::builder()
                    .child(&v)
                    .css_classes(["flat", "favorite-tile"])
                    .tooltip_text("Call")
                    .build();
                let ui = self.clone();
                let first = c.phones.first().map(|p| p.number.clone());
                let uid = c.uid.clone();
                tile.connect_clicked(move |_| match &first {
                    Some(n) => ui.dial(n),
                    None => ui.show_contact(&uid),
                });
                // A long press opens the contact instead.
                let g = gtk::GestureLongPress::new();
                let ui = self.clone();
                let uid = c.uid.clone();
                g.connect_pressed(move |g, _, _| {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    ui.show_contact(&uid);
                });
                tile.add_controller(g);
                flow.append(&tile);
            }
            self.favorites.append(&flow);
        }
        let frequent = self
            .log
            .as_ref()
            .and_then(|l| l.frequent(6).ok())
            .unwrap_or_default();
        if !frequent.is_empty() {
            self.favorites.append(
                &gtk::Label::builder()
                    .label("Frequent")
                    .xalign(0.0)
                    .css_classes(["heading"])
                    .build(),
            );
            let list = gtk::ListBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .css_classes(["boxed-list"])
                .build();
            for (_, raw, _) in frequent {
                let name = book.name_for(&raw);
                let title = name
                    .clone()
                    .unwrap_or_else(|| number::display(&raw, &self.region));
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&title).as_str())
                    .activatable(true)
                    .build();
                if name.is_some() {
                    row.set_subtitle(&number::display(&raw, &self.region));
                }
                row.add_prefix(&avatar(name.as_deref(), 40));
                let call = icon_button("call-start-symbolic", "Call");
                let ui = self.clone();
                let n = raw.clone();
                call.connect_clicked(move |_| ui.dial(&n));
                row.add_suffix(&call);
                let ui = self.clone();
                row.connect_activated(move |_| ui.show_details(&raw));
                list.append(&row);
            }
            self.favorites.append(&list);
        }
        if self.favorites.first_child().is_none() {
            self.favorites.append(
                &adw::StatusPage::builder()
                    .icon_name("starred-symbolic")
                    .title("No favorites yet")
                    .description("Star a contact to call them with one tap.")
                    .vexpand(true)
                    .build(),
            );
        }
    }

    pub fn refresh_recents(self: &Rc<Self>) {
        let calls = self
            .log
            .as_ref()
            .and_then(|l| l.recent(200).ok())
            .unwrap_or_default();
        let total = calls.len();
        let mut numbers = Vec::with_capacity(total);
        let mut objects = Vec::with_capacity(total);
        if total > 0 {
            let now = omatel_store::now_ms();
            let book = self.book.borrow();
            for (idx, c) in calls.into_iter().enumerate() {
                let name = book.name_for(&c.raw_number);
                let title = name.unwrap_or_else(|| number::display(&c.raw_number, &self.region));
                let (icon, warn, word) = util::outcome_look(c.direction, c.outcome);
                let mut subtitle = format!("{word} · {}", util::relative_time(c.started_at, now));
                if c.duration > 0 {
                    subtitle.push_str(&format!(" · {}", util::format_duration(c.duration)));
                }
                numbers.push(c.raw_number.clone());
                objects.push(glib::BoxedAnyObject::new(RecentsListItem {
                    raw_number: c.raw_number,
                    title,
                    subtitle,
                    icon,
                    warn,
                    first_in_list: idx == 0,
                    last_in_list: idx + 1 == total,
                }));
            }
        }
        self.recents_store
            .splice(0, self.recents_store.n_items(), &objects);
        self.recents_stack
            .set_visible_child_name(if total == 0 { "empty" } else { "list" });
        *self.recent_numbers.borrow_mut() = numbers;
        self.update_missed_badge();
    }

    pub fn refresh_contacts(self: &Rc<Self>) {
        let q = self.contacts_search.text().to_string();
        let (items, uids) = {
            let book = self.book.borrow();
            let found = book.search(&q);
            build_contact_items(&found, &q, &self.region)
        };
        let empty = uids.is_empty();
        let objects: Vec<glib::BoxedAnyObject> =
            items.into_iter().map(glib::BoxedAnyObject::new).collect();
        self.contacts_store
            .splice(0, self.contacts_store.n_items(), &objects);
        self.contacts_stack
            .set_visible_child_name(if empty { "empty" } else { "list" });
        if empty && !q.is_empty() {
            self.contacts_empty.set_title("No matches");
            self.contacts_empty.set_description(None);
            self.contacts_empty_import.set_visible(false);
        } else {
            self.contacts_empty.set_title("No contacts yet");
            self.contacts_empty
                .set_description(Some(crate::app::NO_CONTACTS_HINT));
            self.contacts_empty_import.set_visible(true);
        }
        *self.contact_uids.borrow_mut() = uids;
    }
}

#[cfg(test)]
mod tests {
    use omatel_contacts::{Contact, Phone, PhoneKind};

    use super::{build_contact_items, ContactListItem};

    fn make_contact(uid: &str, name: &str, phone: Option<&str>, starred: bool) -> Contact {
        let mut c = Contact::new(name);
        c.uid = uid.to_string();
        if let Some(p) = phone {
            c.phones.push(Phone {
                number: p.to_string(),
                kind: PhoneKind::Mobile,
                label: String::new(),
            });
        }
        c.set_starred(starred);
        c
    }

    #[test]
    fn groups_letters_and_appends_import_footer_when_not_searching() {
        let c1 = make_contact("u1", "alice", Some("+12025550101"), true);
        let c2 = make_contact("u2", "Aaron", None, false);
        let c3 = make_contact("u3", "Bob", Some("+12025550102"), false);
        let refs = [&c1, &c2, &c3];

        let (items, uids) = build_contact_items(&refs, "", "US");
        assert_eq!(uids, vec!["u1", "u2", "u3"]);
        assert_eq!(items.len(), 4);

        assert!(matches!(
            &items[0],
            ContactListItem::Contact {
                uid,
                header: Some('A'),
                first_in_list: true,
                last_in_list: false,
                starred: true,
                subtitle: Some(_),
                ..
            } if uid == "u1"
        ));
        assert!(matches!(
            &items[1],
            ContactListItem::Contact {
                uid,
                header: None,
                first_in_list: false,
                last_in_list: false,
                starred: false,
                subtitle: None,
                ..
            } if uid == "u2"
        ));
        assert!(matches!(
            &items[2],
            ContactListItem::Contact {
                uid,
                header: Some('B'),
                first_in_list: false,
                last_in_list: true,
                ..
            } if uid == "u3"
        ));
        assert_eq!(items[3], ContactListItem::ImportFooter);
    }

    #[test]
    fn omits_headers_and_import_footer_when_searching() {
        let c1 = make_contact("u1", "Alice", Some("+12025550101"), false);
        let refs = [&c1];

        let (items, uids) = build_contact_items(&refs, "ali", "US");
        assert_eq!(uids, vec!["u1"]);
        assert_eq!(items.len(), 1);
        assert!(matches!(
            &items[0],
            ContactListItem::Contact {
                header: None,
                first_in_list: true,
                last_in_list: true,
                ..
            }
        ));
    }

    #[test]
    fn empty_contacts_produces_no_footer() {
        let (items, uids) = build_contact_items(&[], "", "US");
        assert!(items.is_empty());
        assert!(uids.is_empty());
    }

    #[test]
    fn computes_initials_and_deterministic_avatar_color() {
        assert_eq!(super::contact_initials("Alice Smith"), "AS");
        assert_eq!(super::contact_initials("alice"), "A");
        assert_eq!(super::contact_initials("John Paul Jones"), "JJ");
        assert_eq!(super::contact_initials("+1 202 555 0101"), "+0");
        assert_eq!(super::contact_initials("   "), "?");
        let c1 = super::avatar_color_index("Alice Smith");
        let c2 = super::avatar_color_index("Alice Smith");
        assert_eq!(c1, c2);
        assert!(usize::from(c1) < super::AVATAR_COLOR_COUNT);
    }
}
