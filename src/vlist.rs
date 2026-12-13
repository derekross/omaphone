// SPDX-License-Identifier: GPL-3.0-or-later
//! Virtualized `gtk::Scrollable` list widget for Contacts and Recents.
//!
//! Renders only the rows visible in the viewport using per-row cached
//! `gsk::RenderNode`s. Scrolling updates `vadjustment` and queues a redraw
//! without mutating the GTK widget tree, invalidating CSS, or re-measuring
//! ancestor containers.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk, pango};
use gtk4 as gtk;
use libadwaita as adw;

const PAD_V: f32 = 12.0;
const SIDE_MARGIN: f32 = 12.0;
const MAX_CARD_W: f32 = 600.0;
const CARD_RADIUS: f32 = 12.0;
const HEADER_H: f32 = 34.0;
const ROW_H: f32 = 68.0;
const FOOTER_H: f32 = 72.0;
const AVATAR_SIZE: f32 = 40.0;
const ICON_SIZE: i32 = 16;
const ACTION_HIT_W: f32 = 64.0;
const CACHE_LIMIT: usize = 96;
const CACHE_KEEP_MARGIN: usize = 24;

pub const AVATAR_COLOR_COUNT: usize = 14;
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

/// Data model entry rendered by [`VirtualList`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VirtualRow {
    Header {
        letter: String,
        first_in_list: bool,
    },
    Contact {
        uid: String,
        name: String,
        initials: String,
        color_idx: u8,
        subtitle: Option<String>,
        starred: bool,
        first_in_list: bool,
        last_in_list: bool,
    },
    Recent {
        raw_number: String,
        title: String,
        subtitle: String,
        icon: &'static str,
        warn: bool,
        first_in_list: bool,
        last_in_list: bool,
    },
    ImportFooter,
}

impl VirtualRow {
    pub fn height(&self) -> f32 {
        match self {
            Self::Header { .. } => HEADER_H,
            Self::Contact { .. } | Self::Recent { .. } => ROW_H,
            Self::ImportFooter => FOOTER_H,
        }
    }

    pub fn is_activatable(&self) -> bool {
        !matches!(self, Self::Header { .. })
    }
}

/// Zero-size CSS probe widgets used to read live theme colors without
/// hardcoding palette hex values or toggling classes during scroll.
#[derive(Clone)]
pub struct ThemeProbes {
    pub card_bg: gtk::Widget,
    pub missed_fg: gtk::Widget,
}

type ActivateCb = Rc<dyn Fn(&VirtualRow, bool)>;

/// Compute cumulative top-Y offsets (`len == rows.len() + 1`).
fn compute_offsets(rows: &[VirtualRow]) -> Vec<f32> {
    let mut offsets = Vec::with_capacity(rows.len() + 1);
    let mut y = PAD_V;
    offsets.push(y);
    for row in rows {
        y += row.height();
        offsets.push(y);
    }
    offsets
}

/// Return `[first, last)` row index slice intersecting `[scroll_y, scroll_y + view_h]`.
fn visible_range(offsets: &[f32], scroll_y: f32, view_h: f32) -> (usize, usize) {
    let n = offsets.len().saturating_sub(1);
    if n == 0 || view_h <= 0.0 {
        return (0, 0);
    }
    // First row whose bottom (`offsets[i + 1]`) is strictly greater than `scroll_y`.
    let first = offsets[1..].partition_point(|&bottom| bottom <= scroll_y);
    let view_bottom = scroll_y + view_h;
    // First row whose top (`offsets[i]`) is `>= view_bottom`.
    let last = offsets[..n].partition_point(|&top| top < view_bottom);
    (first.min(n), last.min(n))
}

/// Find the row index containing content coordinate `content_y`, if any.
fn row_at_y(offsets: &[f32], content_y: f32) -> Option<usize> {
    let n = offsets.len().saturating_sub(1);
    if n == 0 || content_y < offsets[0] || content_y >= offsets[n] {
        return None;
    }
    let idx = offsets[1..].partition_point(|&bottom| bottom <= content_y);
    (idx < n).then_some(idx)
}

fn card_bounds(widget_w: f32) -> (f32, f32) {
    let card_w = MAX_CARD_W.min((widget_w - SIDE_MARGIN * 2.0).max(0.0));
    let card_x = (widget_w - card_w) * 0.5;
    (card_x, card_w)
}

fn with_alpha(c: gdk::RGBA, alpha: f32) -> gdk::RGBA {
    gdk::RGBA::new(c.red(), c.green(), c.blue(), c.alpha() * alpha)
}

fn rounded_card_rect(rect: graphene::Rect, top: bool, bottom: bool) -> gsk::RoundedRect {
    let tr = if top {
        graphene::Size::new(CARD_RADIUS, CARD_RADIUS)
    } else {
        graphene::Size::zero()
    };
    let br = if bottom {
        graphene::Size::new(CARD_RADIUS, CARD_RADIUS)
    } else {
        graphene::Size::zero()
    };
    gsk::RoundedRect::new(rect, tr, tr, br, br)
}

mod imp {
    use super::*;

    pub struct VirtualList {
        pub vadj: RefCell<Option<gtk::Adjustment>>,
        pub hadj: RefCell<Option<gtk::Adjustment>>,
        pub vadj_sig: RefCell<Option<glib::SignalHandlerId>>,
        pub scroll_y: Cell<f64>,
        pub rows: RefCell<Vec<VirtualRow>>,
        pub offsets: RefCell<Vec<f32>>,
        pub cache: RefCell<HashMap<usize, gsk::RenderNode>>,
        pub cache_w: Cell<i32>,
        pub cache_scale: Cell<i32>,
        pub cache_colors: Cell<Option<(gdk::RGBA, gdk::RGBA, gdk::RGBA)>>,
        pub probes: RefCell<Option<ThemeProbes>>,
        pub on_activate: RefCell<Option<ActivateCb>>,
        pub pressed_row: Cell<Option<usize>>,
        pub press_pos: Cell<(f64, f64)>,
        pub press_scroll_y: Cell<f64>,
        pub l_title: RefCell<Option<pango::Layout>>,
        pub l_sub: RefCell<Option<pango::Layout>>,
        pub l_header: RefCell<Option<pango::Layout>>,
        pub l_init: RefCell<Option<pango::Layout>>,
        pub icon_cache: RefCell<HashMap<(&'static str, i32), gtk::IconPaintable>>,
    }

    impl Default for VirtualList {
        fn default() -> Self {
            Self {
                vadj: RefCell::new(None),
                hadj: RefCell::new(None),
                vadj_sig: RefCell::new(None),
                scroll_y: Cell::new(0.0),
                rows: RefCell::new(Vec::new()),
                offsets: RefCell::new(vec![PAD_V]),
                cache: RefCell::new(HashMap::with_capacity(64)),
                cache_w: Cell::new(0),
                cache_scale: Cell::new(0),
                cache_colors: Cell::new(None),
                probes: RefCell::new(None),
                on_activate: RefCell::new(None),
                pressed_row: Cell::new(None),
                press_pos: Cell::new((0.0, 0.0)),
                press_scroll_y: Cell::new(0.0),
                l_title: RefCell::new(None),
                l_sub: RefCell::new(None),
                l_header: RefCell::new(None),
                l_init: RefCell::new(None),
                icon_cache: RefCell::new(HashMap::new()),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for VirtualList {
        const NAME: &'static str = "OmaphoneVirtualList";
        type Type = super::VirtualList;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Scrollable,);
    }

    impl ObjectImpl for VirtualList {
        fn properties() -> &'static [glib::ParamSpec] {
            use std::sync::OnceLock;
            static PROPS: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPS.get_or_init(|| {
                vec![
                    glib::ParamSpecOverride::for_interface::<gtk::Scrollable>("hadjustment"),
                    glib::ParamSpecOverride::for_interface::<gtk::Scrollable>("vadjustment"),
                    glib::ParamSpecOverride::for_interface::<gtk::Scrollable>("hscroll-policy"),
                    glib::ParamSpecOverride::for_interface::<gtk::Scrollable>("vscroll-policy"),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "vadjustment" => {
                    if let (Some(old), Some(sig)) = (
                        self.vadj.borrow().as_ref(),
                        self.vadj_sig.borrow_mut().take(),
                    ) {
                        old.disconnect(sig);
                    }
                    let adj = value.get::<Option<gtk::Adjustment>>().ok().flatten();
                    if let Some(ref a) = adj {
                        let obj = self.obj().downgrade();
                        let sig = a.connect_value_changed(move |a| {
                            if let Some(w) = obj.upgrade() {
                                let imp = w.imp();
                                let new_y = a.value();
                                imp.scroll_y.set(new_y);
                                if imp.pressed_row.get().is_some()
                                    && (new_y - imp.press_scroll_y.get()).abs() > 6.0
                                {
                                    imp.pressed_row.set(None);
                                }
                                w.queue_draw();
                            }
                        });
                        *self.vadj_sig.borrow_mut() = Some(sig);
                    }
                    *self.vadj.borrow_mut() = adj;
                    self.sync_adj();
                }
                "hadjustment" => {
                    *self.hadj.borrow_mut() = value.get::<Option<gtk::Adjustment>>().ok().flatten();
                }
                _ => {}
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "vadjustment" => self.vadj.borrow().to_value(),
                "hadjustment" => self.hadj.borrow().to_value(),
                "hscroll-policy" | "vscroll-policy" => gtk::ScrollablePolicy::Minimum.to_value(),
                _ => unreachable!(),
            }
        }
    }

    impl ScrollableImpl for VirtualList {}

    impl WidgetImpl for VirtualList {
        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let scale = self.obj().scale_factor().max(1);
            if self.cache_w.get() != width || self.cache_scale.get() != scale {
                self.cache.borrow_mut().clear();
                self.cache_w.set(width);
                self.cache_scale.set(scale);
            }
            self.sync_adj_h(f64::from(height));
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let w = self.obj().width() as f32;
            let h = self.obj().height() as f32;
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            let colors = self.theme_colors();
            if self.cache_colors.get() != Some(colors) {
                self.cache.borrow_mut().clear();
                self.cache_colors.set(Some(colors));
            }
            let y0 = self.scroll_y.get() as f32;
            let offsets = self.offsets.borrow();
            let (first, last) = visible_range(&offsets, y0, h);
            if first >= last {
                return;
            }

            let pressed = self.pressed_row.get();
            let (card_x, card_w) = card_bounds(w);
            let fg = self.obj().color();

            for idx in first..last {
                let node = self.get_or_build_row(idx, w, first, last);
                let row_y = offsets[idx] - y0;
                snapshot.save();
                snapshot.translate(&graphene::Point::new(0.0, row_y));
                snapshot.append_node(&node);
                if pressed == Some(idx) {
                    let row_h = offsets[idx + 1] - offsets[idx];
                    let overlay = with_alpha(fg, 0.08);
                    let rows = self.rows.borrow();
                    match rows.get(idx) {
                        Some(VirtualRow::ImportFooter) => {
                            let pill_w = 188.0_f32.min(card_w);
                            let pill_h = 44.0_f32;
                            let pill = graphene::Rect::new(
                                (w - pill_w) * 0.5,
                                (row_h - pill_h) * 0.5,
                                pill_w,
                                pill_h,
                            );
                            let rr = gsk::RoundedRect::from_rect(pill, pill_h * 0.5);
                            snapshot.push_rounded_clip(&rr);
                            snapshot.append_color(&overlay, &pill);
                            snapshot.pop();
                        }
                        Some(
                            VirtualRow::Contact {
                                first_in_list,
                                last_in_list,
                                ..
                            }
                            | VirtualRow::Recent {
                                first_in_list,
                                last_in_list,
                                ..
                            },
                        ) => {
                            let rect = graphene::Rect::new(card_x, 0.0, card_w, row_h);
                            if *first_in_list || *last_in_list {
                                let rr = rounded_card_rect(rect, *first_in_list, *last_in_list);
                                snapshot.push_rounded_clip(&rr);
                                snapshot.append_color(&overlay, &rect);
                                snapshot.pop();
                            } else {
                                snapshot.append_color(&overlay, &rect);
                            }
                        }
                        _ => {}
                    }
                }
                snapshot.restore();
            }
        }
    }

    impl VirtualList {
        pub fn sync_adj(&self) {
            let h = f64::from(self.obj().height().max(1));
            self.sync_adj_h(h);
        }

        fn sync_adj_h(&self, h: f64) {
            if let Some(ref adj) = *self.vadj.borrow() {
                let total = f64::from(*self.offsets.borrow().last().unwrap_or(&PAD_V) + PAD_V);
                let upper = total.max(h);
                let val = self.scroll_y.get().clamp(0.0, (upper - h).max(0.0));
                self.scroll_y.set(val);
                adj.configure(val, 0.0, upper, f64::from(ROW_H), h * 0.9, h);
            }
        }

        fn lookup_icon(&self, name: &'static str) -> gtk::IconPaintable {
            let obj = self.obj();
            let scale = obj.scale_factor().max(1);
            let mut cache = self.icon_cache.borrow_mut();
            cache
                .entry((name, scale))
                .or_insert_with(|| {
                    let theme = gtk::IconTheme::for_display(&obj.display());
                    theme.lookup_icon(
                        name,
                        &[],
                        ICON_SIZE,
                        scale,
                        obj.direction(),
                        gtk::IconLookupFlags::empty(),
                    )
                })
                .clone()
        }

        fn theme_colors(&self) -> (gdk::RGBA, gdk::RGBA, gdk::RGBA) {
            let fg = self.obj().color();
            if let Some(ref probes) = *self.probes.borrow() {
                (probes.card_bg.color(), fg, probes.missed_fg.color())
            } else {
                (
                    with_alpha(fg, 0.08),
                    fg,
                    gdk::RGBA::new(
                        0xe0 as f32 / 255.0,
                        0x1b as f32 / 255.0,
                        0x24 as f32 / 255.0,
                        1.0,
                    ),
                )
            }
        }

        fn get_or_build_row(
            &self,
            idx: usize,
            w: f32,
            vis_first: usize,
            vis_last: usize,
        ) -> gsk::RenderNode {
            if let Some(node) = self.cache.borrow().get(&idx) {
                return node.clone();
            }
            let obj = self.obj();
            let (card_bg, fg, missed_fg) = self.theme_colors();
            let sub_fg = with_alpha(fg, 0.58);
            let sep_color = with_alpha(fg, 0.08);
            let (card_x, card_w) = card_bounds(w);

            let rows = self.rows.borrow();
            let row = &rows[idx];
            let row_h = row.height();
            let snap = gtk::Snapshot::new();

            match row {
                VirtualRow::Header {
                    letter,
                    first_in_list,
                } => {
                    let rect = graphene::Rect::new(card_x, 0.0, card_w, row_h);
                    if *first_in_list {
                        let rr = rounded_card_rect(rect, true, false);
                        snap.push_rounded_clip(&rr);
                        snap.append_color(&card_bg, &rect);
                        snap.pop();
                    } else {
                        snap.append_color(&card_bg, &rect);
                    }
                    snap.append_color(
                        &sep_color,
                        &graphene::Rect::new(card_x, row_h - 1.0, card_w, 1.0),
                    );

                    let mut lh_slot = self.l_header.borrow_mut();
                    let lh = lh_slot.get_or_insert_with(|| {
                        let l = obj.create_pango_layout(None);
                        let mut d = pango::FontDescription::new();
                        d.set_weight(pango::Weight::Bold);
                        d.set_absolute_size(14.0 * f64::from(pango::SCALE));
                        l.set_font_description(Some(&d));
                        l.set_single_paragraph_mode(true);
                        l
                    });
                    lh.set_text(letter);
                    let (_, th) = lh.pixel_size();
                    snap.save();
                    snap.translate(&graphene::Point::new(
                        card_x + 12.0,
                        (row_h - th as f32) * 0.5,
                    ));
                    snap.append_layout(lh, &sub_fg);
                    snap.restore();
                }

                VirtualRow::Contact {
                    name,
                    initials,
                    color_idx,
                    subtitle,
                    starred,
                    first_in_list,
                    last_in_list,
                    ..
                } => {
                    let rect = graphene::Rect::new(card_x, 0.0, card_w, row_h);
                    if *first_in_list || *last_in_list {
                        let rr = rounded_card_rect(rect, *first_in_list, *last_in_list);
                        snap.push_rounded_clip(&rr);
                        snap.append_color(&card_bg, &rect);
                        snap.pop();
                    } else {
                        snap.append_color(&card_bg, &rect);
                    }
                    if !*last_in_list {
                        snap.append_color(
                            &sep_color,
                            &graphene::Rect::new(card_x, row_h - 1.0, card_w, 1.0),
                        );
                    }

                    // Circular initials avatar
                    let (r, g, b) = AVATAR_PALETTE[usize::from(*color_idx) % AVATAR_COLOR_COUNT];
                    let av_rect = graphene::Rect::new(
                        card_x + 12.0,
                        (row_h - AVATAR_SIZE) * 0.5,
                        AVATAR_SIZE,
                        AVATAR_SIZE,
                    );
                    let av_rr = gsk::RoundedRect::from_rect(av_rect, AVATAR_SIZE * 0.5);
                    snap.push_rounded_clip(&av_rr);
                    snap.append_color(&gdk::RGBA::new(r, g, b, 1.0), &av_rect);
                    snap.pop();

                    let mut li_slot = self.l_init.borrow_mut();
                    let li = li_slot.get_or_insert_with(|| {
                        let l = obj.create_pango_layout(None);
                        let mut d = pango::FontDescription::new();
                        d.set_weight(pango::Weight::Bold);
                        d.set_absolute_size(15.0 * f64::from(pango::SCALE));
                        l.set_font_description(Some(&d));
                        l
                    });
                    li.set_text(initials);
                    let (iw, ih) = li.pixel_size();
                    snap.save();
                    snap.translate(&graphene::Point::new(
                        card_x + 12.0 + (AVATAR_SIZE - iw as f32) * 0.5,
                        (row_h - ih as f32) * 0.5,
                    ));
                    snap.append_layout(li, &gdk::RGBA::WHITE);
                    snap.restore();

                    let right_pad = if *starred { 44.0 } else { 16.0 };
                    let text_x = card_x + 64.0;
                    let text_w =
                        ((card_w - 64.0 - right_pad).max(40.0) * pango::SCALE as f32) as i32;

                    let mut lt_slot = self.l_title.borrow_mut();
                    let lt = lt_slot.get_or_insert_with(|| {
                        let l = obj.create_pango_layout(None);
                        let mut d = pango::FontDescription::new();
                        d.set_absolute_size(15.0 * f64::from(pango::SCALE));
                        l.set_font_description(Some(&d));
                        l.set_ellipsize(pango::EllipsizeMode::End);
                        l.set_single_paragraph_mode(true);
                        l
                    });
                    lt.set_width(text_w);
                    lt.set_text(name);
                    let (_, th) = lt.pixel_size();

                    if let Some(sub) = subtitle {
                        let mut ls_slot = self.l_sub.borrow_mut();
                        let ls = ls_slot.get_or_insert_with(|| {
                            let l = obj.create_pango_layout(None);
                            let mut d = pango::FontDescription::new();
                            d.set_absolute_size(12.5 * f64::from(pango::SCALE));
                            l.set_font_description(Some(&d));
                            l.set_ellipsize(pango::EllipsizeMode::End);
                            l.set_single_paragraph_mode(true);
                            l
                        });
                        ls.set_width(text_w);
                        ls.set_text(sub);
                        let (_, sh) = ls.pixel_size();
                        let block_h = th as f32 + 2.0 + sh as f32;
                        let top_y = (row_h - block_h) * 0.5;
                        snap.save();
                        snap.translate(&graphene::Point::new(text_x, top_y));
                        snap.append_layout(lt, &fg);
                        snap.restore();
                        snap.save();
                        snap.translate(&graphene::Point::new(text_x, top_y + th as f32 + 2.0));
                        snap.append_layout(ls, &sub_fg);
                        snap.restore();
                    } else {
                        snap.save();
                        snap.translate(&graphene::Point::new(text_x, (row_h - th as f32) * 0.5));
                        snap.append_layout(lt, &fg);
                        snap.restore();
                    }

                    if *starred {
                        let star = self.lookup_icon("starred-symbolic");
                        let s = f64::from(ICON_SIZE);
                        snap.save();
                        snap.translate(&graphene::Point::new(
                            card_x + card_w - 28.0,
                            (row_h - ICON_SIZE as f32) * 0.5,
                        ));
                        star.snapshot_symbolic(&snap, s, s, &[fg, fg, fg, fg]);
                        snap.restore();
                    }
                }

                VirtualRow::Recent {
                    title,
                    subtitle,
                    icon,
                    warn,
                    first_in_list,
                    last_in_list,
                    ..
                } => {
                    let rect = graphene::Rect::new(card_x, 0.0, card_w, row_h);
                    if *first_in_list || *last_in_list {
                        let rr = rounded_card_rect(rect, *first_in_list, *last_in_list);
                        snap.push_rounded_clip(&rr);
                        snap.append_color(&card_bg, &rect);
                        snap.pop();
                    } else {
                        snap.append_color(&card_bg, &rect);
                    }
                    if !*last_in_list {
                        snap.append_color(
                            &sep_color,
                            &graphene::Rect::new(card_x, row_h - 1.0, card_w, 1.0),
                        );
                    }

                    // Call direction symbolic icon
                    let dir_icon = self.lookup_icon(icon);
                    let dir_color = if *warn { missed_fg } else { fg };
                    let s = f64::from(ICON_SIZE);
                    snap.save();
                    snap.translate(&graphene::Point::new(
                        card_x + 14.0,
                        (row_h - ICON_SIZE as f32) * 0.5,
                    ));
                    dir_icon.snapshot_symbolic(
                        &snap,
                        s,
                        s,
                        &[dir_color, dir_color, dir_color, dir_color],
                    );
                    snap.restore();

                    let text_x = card_x + 42.0;
                    let text_w =
                        ((card_w - 42.0 - ACTION_HIT_W).max(40.0) * pango::SCALE as f32) as i32;

                    let mut lt_slot = self.l_title.borrow_mut();
                    let lt = lt_slot.get_or_insert_with(|| {
                        let l = obj.create_pango_layout(None);
                        let mut d = pango::FontDescription::new();
                        d.set_absolute_size(15.0 * f64::from(pango::SCALE));
                        l.set_font_description(Some(&d));
                        l.set_ellipsize(pango::EllipsizeMode::End);
                        l.set_single_paragraph_mode(true);
                        l
                    });
                    lt.set_width(text_w);
                    lt.set_text(title);
                    let (_, th) = lt.pixel_size();

                    let mut ls_slot = self.l_sub.borrow_mut();
                    let ls = ls_slot.get_or_insert_with(|| {
                        let l = obj.create_pango_layout(None);
                        let mut d = pango::FontDescription::new();
                        d.set_absolute_size(12.5 * f64::from(pango::SCALE));
                        l.set_font_description(Some(&d));
                        l.set_ellipsize(pango::EllipsizeMode::End);
                        l.set_single_paragraph_mode(true);
                        l
                    });
                    ls.set_width(text_w);
                    ls.set_text(subtitle);
                    let (_, sh) = ls.pixel_size();

                    let block_h = th as f32 + 2.0 + sh as f32;
                    let top_y = (row_h - block_h) * 0.5;
                    snap.save();
                    snap.translate(&graphene::Point::new(text_x, top_y));
                    snap.append_layout(lt, &fg);
                    snap.restore();
                    snap.save();
                    snap.translate(&graphene::Point::new(text_x, top_y + th as f32 + 2.0));
                    snap.append_layout(ls, &sub_fg);
                    snap.restore();

                    // Right-side call-back icon
                    let call_icon = self.lookup_icon("call-start-symbolic");
                    snap.save();
                    snap.translate(&graphene::Point::new(
                        card_x + card_w - 36.0,
                        (row_h - ICON_SIZE as f32) * 0.5,
                    ));
                    call_icon.snapshot_symbolic(&snap, s, s, &[fg, fg, fg, fg]);
                    snap.restore();
                }

                VirtualRow::ImportFooter => {
                    let pill_w = 188.0_f32.min(card_w);
                    let pill_h = 44.0_f32;
                    let pill = graphene::Rect::new(
                        (w - pill_w) * 0.5,
                        (row_h - pill_h) * 0.5 + 4.0,
                        pill_w,
                        pill_h,
                    );
                    let rr = gsk::RoundedRect::from_rect(pill, pill_h * 0.5);
                    snap.push_rounded_clip(&rr);
                    snap.append_color(&with_alpha(fg, 0.10), &pill);
                    snap.pop();

                    let mut lh_slot = self.l_header.borrow_mut();
                    let lh = lh_slot.get_or_insert_with(|| {
                        let l = obj.create_pango_layout(None);
                        let mut d = pango::FontDescription::new();
                        d.set_weight(pango::Weight::Bold);
                        d.set_absolute_size(14.0 * f64::from(pango::SCALE));
                        l.set_font_description(Some(&d));
                        l.set_single_paragraph_mode(true);
                        l
                    });
                    lh.set_text("Import contacts…");
                    let (tw, th) = lh.pixel_size();
                    snap.save();
                    snap.translate(&graphene::Point::new(
                        pill.x() + (pill_w - tw as f32) * 0.5,
                        pill.y() + (pill_h - th as f32) * 0.5,
                    ));
                    snap.append_layout(lh, &fg);
                    snap.restore();
                }
            }

            let node = snap.to_node().unwrap_or_else(|| {
                gsk::ColorNode::new(&gdk::RGBA::TRANSPARENT, &graphene::Rect::zero()).upcast()
            });
            let mut cache = self.cache.borrow_mut();
            if cache.len() >= CACHE_LIMIT {
                let keep_lo = vis_first.saturating_sub(CACHE_KEEP_MARGIN);
                let keep_hi = vis_last.saturating_add(CACHE_KEEP_MARGIN);
                cache.retain(|&k, _| k >= keep_lo && k <= keep_hi);
            }
            cache.insert(idx, node.clone());
            node
        }
    }
}

glib::wrapper! {
    pub struct VirtualList(ObjectSubclass<imp::VirtualList>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl VirtualList {
    pub fn new() -> Self {
        let obj: Self = glib::Object::new();
        obj.set_overflow(gtk::Overflow::Hidden);
        obj.set_focusable(true);
        obj.add_css_class("vlist-card-fg");

        let click = gtk::GestureClick::new();
        let w_press = obj.downgrade();
        click.connect_pressed(move |_, _n_press, x, y| {
            let Some(w) = w_press.upgrade() else { return };
            let imp = w.imp();
            let scroll_y = imp.scroll_y.get();
            let content_y = y as f32 + scroll_y as f32;
            let hit = {
                let offsets = imp.offsets.borrow();
                let rows = imp.rows.borrow();
                row_at_y(&offsets, content_y)
                    .filter(|&i| rows.get(i).is_some_and(VirtualRow::is_activatable))
            };
            imp.pressed_row.set(hit);
            imp.press_pos.set((x, y));
            imp.press_scroll_y.set(scroll_y);
            if hit.is_some() {
                w.queue_draw();
            }
        });

        let w_rel = obj.downgrade();
        click.connect_released(move |_, _n_press, x, y| {
            let Some(w) = w_rel.upgrade() else { return };
            let imp = w.imp();
            let pressed = imp.pressed_row.take();
            if pressed.is_some() {
                w.queue_draw();
            }
            let Some(idx) = pressed else { return };
            let (px, py) = imp.press_pos.get();
            let scroll_y = imp.scroll_y.get();
            if (x - px).abs() > 24.0
                || (y - py).abs() > 24.0
                || (scroll_y - imp.press_scroll_y.get()).abs() > 12.0
            {
                return;
            }
            let ww = w.width() as f32;
            let (card_x, card_w) = card_bounds(ww);
            let secondary = (x as f32) >= card_x + card_w - ACTION_HIT_W;
            let row_clone = imp.rows.borrow().get(idx).cloned();
            let cb = imp.on_activate.borrow().clone();
            if let (Some(row), Some(cb)) = (row_clone, cb) {
                cb(&row, secondary);
            }
        });

        let w_stop = obj.downgrade();
        click.connect_stopped(move |_| {
            if let Some(w) = w_stop.upgrade() {
                if w.imp().pressed_row.take().is_some() {
                    w.queue_draw();
                }
            }
        });

        obj.add_controller(click);
        obj
    }

    pub fn set_theme_probes(&self, probes: ThemeProbes) {
        *self.imp().probes.borrow_mut() = Some(probes);
        self.imp().cache.borrow_mut().clear();
        self.queue_draw();
    }

    pub fn set_rows(&self, rows: Vec<VirtualRow>) {
        let offsets = compute_offsets(&rows);
        let imp = self.imp();
        *imp.rows.borrow_mut() = rows;
        *imp.offsets.borrow_mut() = offsets;
        imp.cache.borrow_mut().clear();
        imp.pressed_row.set(None);
        imp.sync_adj();
        self.queue_draw();
    }

    pub fn connect_activate<F: Fn(&VirtualRow, bool) + 'static>(&self, f: F) {
        *self.imp().on_activate.borrow_mut() = Some(Rc::new(f));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_and_hit_testing_handle_mixed_row_heights() {
        let rows = vec![
            VirtualRow::Header {
                letter: "A".into(),
                first_in_list: true,
            },
            VirtualRow::Contact {
                uid: "u1".into(),
                name: "Alice".into(),
                initials: "A".into(),
                color_idx: 0,
                subtitle: Some("+1 555".into()),
                starred: false,
                first_in_list: false,
                last_in_list: true,
            },
            VirtualRow::ImportFooter,
        ];
        let offsets = compute_offsets(&rows);
        assert_eq!(offsets.len(), 4);
        assert_eq!(offsets[0], PAD_V);
        assert_eq!(offsets[1], PAD_V + HEADER_H);
        assert_eq!(offsets[2], PAD_V + HEADER_H + ROW_H);
        assert_eq!(offsets[3], PAD_V + HEADER_H + ROW_H + FOOTER_H);

        assert_eq!(row_at_y(&offsets, PAD_V - 1.0), None);
        assert_eq!(row_at_y(&offsets, PAD_V + 1.0), Some(0));
        assert_eq!(row_at_y(&offsets, PAD_V + HEADER_H + 5.0), Some(1));
        assert_eq!(row_at_y(&offsets, PAD_V + HEADER_H + ROW_H + 5.0), Some(2));
        assert_eq!(row_at_y(&offsets, offsets[3] + 1.0), None);

        assert_eq!(visible_range(&offsets, 0.0, 40.0), (0, 1));
        assert_eq!(visible_range(&offsets, 0.0, 200.0), (0, 3));
        assert_eq!(
            visible_range(&offsets, PAD_V + HEADER_H + 1.0, 60.0),
            (1, 2)
        );
    }

    #[test]
    fn empty_list_has_empty_visible_range_and_no_hits() {
        let offsets = compute_offsets(&[]);
        assert_eq!(visible_range(&offsets, 0.0, 800.0), (0, 0));
        assert_eq!(row_at_y(&offsets, 20.0), None);
    }
}
