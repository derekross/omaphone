// SPDX-License-Identifier: GPL-3.0-or-later
//! The four tabs: Favorites, Recents, Contacts and Keypad.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;
use omatel_contacts::{number, Contact};

use crate::app::{build_dialpad, Ui};
use crate::util;
use crate::vlist::{ThemeProbes, VirtualRow, AVATAR_COLOR_COUNT};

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

/// Build the virtualized model rows and parallel UID list for the Contacts tab.
pub fn build_contact_items(
    contacts: &[&Contact],
    query: &str,
    region: &str,
) -> (Vec<VirtualRow>, Vec<String>) {
    let show_headers = query.is_empty();
    let total = contacts.len();
    let mut items = Vec::with_capacity(total + 32);
    let mut uids = Vec::with_capacity(total);
    let mut last_letter: Option<char> = None;

    for (idx, c) in contacts.iter().enumerate() {
        let name = c.display_name();
        let letter = name
            .chars()
            .next()
            .map(|ch| ch.to_uppercase().next().unwrap_or(ch))
            .unwrap_or('#');
        let added_header = if show_headers && last_letter != Some(letter) {
            last_letter = Some(letter);
            items.push(VirtualRow::Header {
                letter: letter.to_string(),
                first_in_list: items.is_empty(),
            });
            true
        } else {
            false
        };
        let initials = contact_initials(&name);
        let color_idx = avatar_color_index(&name);
        let subtitle = c.phones.first().map(|p| number::display(&p.number, region));
        uids.push(c.uid.clone());
        items.push(VirtualRow::Contact {
            uid: c.uid.clone(),
            name,
            initials,
            color_idx,
            subtitle,
            starred: c.starred(),
            first_in_list: idx == 0 && !added_header,
            last_in_list: idx + 1 == total,
        });
    }

    if show_headers && total > 0 {
        items.push(VirtualRow::ImportFooter);
    }

    (items, uids)
}

fn attach_theme_probes(container: &gtk::Box) -> ThemeProbes {
    let card_bg = gtk::Box::builder()
        .css_classes(["vlist-card-bg-probe"])
        .can_target(false)
        .focusable(false)
        .build();
    let missed_fg = gtk::Box::builder()
        .css_classes(["missed"])
        .can_target(false)
        .focusable(false)
        .build();
    container.append(&card_bg);
    container.append(&missed_fg);
    ThemeProbes {
        card_bg: card_bg.upcast(),
        missed_fg: missed_fg.upcast(),
    }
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

        // Recents (virtualized gtk::Scrollable list with cached per-row render nodes)
        let recents_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let recents_probes = attach_theme_probes(&recents_page);
        self.recents_view.set_theme_probes(recents_probes);
        let ui_rec = self.clone();
        self.recents_view.connect_activate(move |row, secondary| {
            if let VirtualRow::Recent { raw_number, .. } = row {
                if secondary {
                    ui_rec.dial(raw_number);
                } else {
                    ui_rec.show_details(raw_number);
                }
            }
        });
        let recents_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&self.recents_view)
            .vexpand(true)
            .build();
        recents_page.append(&recents_scroll);
        let recents_empty = adw::StatusPage::builder()
            .icon_name("document-open-recent-symbolic")
            .title("No calls yet")
            .description("Calls you make and receive show here.")
            .vexpand(true)
            .build();
        self.recents_stack.add_named(&recents_page, Some("list"));
        self.recents_stack.add_named(&recents_empty, Some("empty"));
        self.recents_stack.set_vexpand(true);
        self.views.add_titled_with_icon(
            &self.recents_stack,
            Some("recents"),
            "Recents",
            "document-open-recent-symbolic",
        );

        // Contacts (virtualized gtk::Scrollable list with cached per-row render nodes)
        let contacts = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let contacts_probes = attach_theme_probes(&contacts);
        self.contacts_view.set_theme_probes(contacts_probes);
        let search_clamp = adw::Clamp::builder()
            .maximum_size(600)
            .child(&self.contacts_search)
            .margin_start(12)
            .margin_end(12)
            .margin_top(8)
            .build();
        contacts.append(&search_clamp);
        let contacts_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&self.contacts_view)
            .vexpand(true)
            .build();
        self.contacts_stack
            .add_named(&contacts_scroll, Some("list"));
        self.contacts_stack
            .add_named(&self.contacts_empty, Some("empty"));
        self.contacts_stack.set_vexpand(true);
        contacts.append(&self.contacts_stack);
        let ui_con = self.clone();
        self.contacts_view
            .connect_activate(move |row, _secondary| match row {
                VirtualRow::Contact { uid, .. } => ui_con.show_contact(uid),
                VirtualRow::ImportFooter => {
                    let _ = gtk::prelude::WidgetExt::activate_action(
                        &ui_con.window,
                        "app.import-vcf",
                        None,
                    );
                }
                _ => {}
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
        let mut rows = Vec::with_capacity(total);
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
                rows.push(VirtualRow::Recent {
                    raw_number: c.raw_number,
                    title,
                    subtitle,
                    icon,
                    warn,
                    first_in_list: idx == 0,
                    last_in_list: idx + 1 == total,
                });
            }
        }
        self.recents_view.set_rows(rows);
        self.recents_stack
            .set_visible_child_name(if total == 0 { "empty" } else { "list" });
        *self.recent_numbers.borrow_mut() = numbers;
        self.update_missed_badge();
    }

    pub fn refresh_contacts(self: &Rc<Self>) {
        let q = self.contacts_search.text().to_string();
        let (rows, uids) = {
            let book = self.book.borrow();
            let found = book.search(&q);
            build_contact_items(&found, &q, &self.region)
        };
        let empty = uids.is_empty();
        self.contacts_view.set_rows(rows);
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

    use super::build_contact_items;
    use crate::vlist::{VirtualRow, AVATAR_COLOR_COUNT};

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
        assert_eq!(items.len(), 6);

        assert_eq!(
            items[0],
            VirtualRow::Header {
                letter: "A".into(),
                first_in_list: true,
            }
        );
        assert!(matches!(
            &items[1],
            VirtualRow::Contact {
                uid,
                first_in_list: false,
                last_in_list: false,
                starred: true,
                subtitle: Some(_),
                ..
            } if uid == "u1"
        ));
        assert!(matches!(
            &items[2],
            VirtualRow::Contact {
                uid,
                first_in_list: false,
                last_in_list: false,
                starred: false,
                subtitle: None,
                ..
            } if uid == "u2"
        ));
        assert_eq!(
            items[3],
            VirtualRow::Header {
                letter: "B".into(),
                first_in_list: false,
            }
        );
        assert!(matches!(
            &items[4],
            VirtualRow::Contact {
                uid,
                first_in_list: false,
                last_in_list: true,
                ..
            } if uid == "u3"
        ));
        assert_eq!(items[5], VirtualRow::ImportFooter);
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
            VirtualRow::Contact {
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
        assert!(usize::from(c1) < AVATAR_COLOR_COUNT);
    }
}
