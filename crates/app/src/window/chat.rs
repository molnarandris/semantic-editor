//! The Chat pane on the right: the conversation with Claude about the paper
//! (see [`crate::chat`]), an input box below. Ask Claude on a selection
//! makes it what the next question is about: shown above the input box as
//! a remark's quotation is (cut from the paper's render), kept with the
//! question once asked; selecting elsewhere does not change it. While the
//! answer streams in, "Claude is writing…" stands in for it; Stop ends it
//! (what came so far is shown). If it fails before any answer, the question
//! goes back into the input box. Answers are
//! shown by a read-only editor like the paper's (its definitions in
//! force): `@label` shows the paper's number, and a click on it goes there
//! in the paper. A remark Claude proposes (`#remark(block: N, at: "…")[…]`)
//! shows as a card with Go There and Add; nothing is added without Add. A
//! change (`#change(block: N)[…]`) shows as a card with Go There and Apply;
//! nothing changes without Apply. A replacement (`#replace(about: "…",
//! (`find`, `by`))`) shows as a card with the places each pair finds, Show
//! Places (shaded in the paper, Previous and Next) and Apply All. Copy puts an answer's Typst on the clipboard. The
//! conversation is not kept: it ends with the window or the document.

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use editor_widget::{Outside, SemEditor};
use gtk::{gio, glib};

use crate::chat::{self, Author, Event, Message, Quote};
use crate::replace::{Pair, Places};

/// The text colour of a remark card (cream in either theme).
const REMARK_TEXT: &str = "#2e2a22";

/// The paper's header and labels, for an answer to be shown with.
type Context = Box<dyn Fn() -> (String, Vec<Outside>)>;
type Follow = Box<dyn Fn(Place)>;

/// Whether a place (block id, phrase) is in the paper.
type FindPlace = dyn Fn(u64, Option<&str>) -> bool;
/// Add a remark (place, text): its id.
type AddRemark = dyn Fn(u64, Option<&str>, &str) -> Option<u64>;

/// The Typst of blocks (first, last if more than one) now.
type CurrentBlocks = dyn Fn(u64, Option<u64>) -> Option<String>;
/// Replace blocks (first, last if more than one) by Typst: whether they were.
type ApplyChange = dyn Fn(u64, Option<u64>, &str) -> bool;

/// What the chat asks of the paper for a remark Claude proposes.
pub struct RemarkHooks {
    /// Whether its place (block id, phrase) is in the paper.
    pub find: Box<FindPlace>,
    /// Add it (place, text): its id, `None` if it cannot be added.
    pub add: Box<AddRemark>,
    /// Show the remark's card.
    pub show: Box<dyn Fn(u64)>,
}

/// A project file's text by its path.
type FileText = dyn Fn(&str) -> Option<String>;
/// Replace a project file's text (path, text): whether it was.
type SetFile = dyn Fn(&str, &str) -> bool;

/// What the chat asks of the paper for a change Claude proposes.
pub struct ChangeHooks {
    /// The blocks' Typst now, `None` if they are not in the paper (or not
    /// in one list, in order).
    pub current: Box<CurrentBlocks>,
    /// Replace the blocks by this Typst: whether they were.
    pub apply: Box<ApplyChange>,
    /// The paper's header now.
    pub header: Box<dyn Fn() -> String>,
    /// Replace the header: whether it was.
    pub set_header: Box<dyn Fn(&str) -> bool>,
    /// A project file's text now (empty if there is none), `None` if it is
    /// not text (a picture).
    pub file: Box<FileText>,
    /// Replace a project file's text (path, text): whether it was.
    pub set_file: Box<SetFile>,
    /// Add blocks of this Typst after a block: whether they were.
    pub insert: Box<InsertBlocks>,
}

/// Add blocks of this Typst after a block (its id): whether they were.
type InsertBlocks = dyn Fn(u64, &str) -> bool;
/// A replacement's places in the paper now.
type FindPlaces = dyn Fn(&[Pair]) -> Places;
/// Shade a replacement's places in the paper (found again), and select
/// place `i` (counted around, `-1` the last) if given: how many there are.
type ShowPlaces = dyn Fn(&[Pair], Option<isize>) -> usize;
/// Puts a card back as it was.
type Reset = Box<dyn Fn()>;
/// Replace a replacement's places: what came of it.
type ApplyReplacement = dyn Fn(&[Pair]) -> Applied;

/// What came of applying a replacement.
pub struct Applied {
    /// How many places were replaced.
    pub places: usize,
    /// The blocks kept as they were (their new Typst does not import): id
    /// and kind.
    pub kept: Vec<(u64, String)>,
}

/// What the chat asks of the paper for a replacement Claude proposes.
pub struct ReplaceHooks {
    /// Its places in the paper now.
    pub find: Box<FindPlaces>,
    /// Replace them all in one edit: what came of it.
    pub apply: Box<ApplyReplacement>,
    /// Shade its places in the paper, and select one.
    pub show: Box<ShowPlaces>,
    /// Stop shading places.
    pub hide: Box<dyn Fn()>,
}

/// A place of the paper an answer points at.
pub enum Place {
    /// A reference to its label (`@label`).
    Label(String),
    /// A link to its block's id (`#link("block:17")[…]`).
    Block(model::NodeId),
}

pub struct ChatPane {
    pub widget: gtk::Box,
    list: gtk::Box,
    /// Each answer's editor, and the paper's labels they were last given.
    answers: RefCell<Vec<SemEditor>>,
    labels: RefCell<Vec<Outside>>,
    /// The answers' zoom: the paper's (`set_zoom`).
    zoom: Cell<f64>,
    scroller: gtk::ScrolledWindow,
    /// What the view keeps showing as answers render and grow (after
    /// opening, when shown): the end, or the message scrolled to.
    anchor: Rc<RefCell<Anchor>>,
    empty: gtk::Label,
    /// What the next question is about, above the input box: the paper's
    /// render of it, or its Typst before that is rendered.
    quote_box: gtk::Box,
    /// The PDF attached to the next question (its copy, see
    /// `chat::attachments_dir`), shown above the input with its name.
    attachment: RefCell<Option<String>>,
    attach_box: gtk::Box,
    attach_label: gtk::Label,
    quote_picture: gtk::Picture,
    quote_label: gtk::Label,
    status: gtk::Label,
    /// The account's usage limits, right of the status (`show_usage`).
    usage: gtk::Label,
    /// The question being written, typeset like the paper (`set_input`).
    input: SemEditor,
    /// The paper's labels the input box was given.
    input_labels: RefCell<Vec<Outside>>,
    send: gtk::Button,
    messages: RefCell<Vec<Message>>,
    /// What the next question is about (the selection), if anything, and
    /// its picture.
    quote: RefCell<Option<Quote>>,
    quote_paintable: RefCell<Option<gtk::gdk::Paintable>>,
    /// The picture of what the question being answered is about, to put
    /// back with the question if no answer comes.
    asked_paintable: RefCell<Option<gtk::gdk::Paintable>>,
    /// The running `claude`, while an answer is written.
    running: RefCell<Option<gio::Subprocess>>,
    /// Stop was pressed for the running answer.
    stopped: Cell<bool>,
    /// The answer's changes are being compiled (`check_answer`).
    checking: Cell<bool>,
    /// How often this question's answer was sent back to be fixed, and the
    /// last answer sent back (shown if no fixed one comes).
    fixes: Cell<u32>,
    unfixed: RefCell<Option<String>>,
    /// The window's id: Claude's tools read that window's paper.
    window: Cell<u64>,
    /// The answer being written, and how much of it stays when Claude
    /// uses a tool: the proposals made with tools (put in as markup) and
    /// the text before them; text after them ("Let me look.") goes.
    answer_text: RefCell<String>,
    kept: Cell<usize>,
    /// The rules agreed with Claude for this paper (see `chat::Rules`):
    /// saved with the paper, kept when the conversation is cleared.
    paper_rules: RefCell<String>,
    /// This pane, for its cards' buttons (the rules card changes it).
    me: RefCell<Weak<ChatPane>>,
    /// Changes of the conversation (messages added, taken back, cleared)
    /// or of the paper's rules, and how many there were when the paper was
    /// saved or opened (they are saved with it); `on_change` is called
    /// after each.
    changes: Cell<u64>,
    saved_changes: Cell<u64>,
    on_change: RefCell<Option<Box<dyn Fn()>>>,
    context: RefCell<Option<Context>>,
    /// Go to a place of the paper (a click on a reference or a link in an
    /// answer).
    follow: Rc<RefCell<Option<Follow>>>,
    remark_hooks: RefCell<Option<Rc<RemarkHooks>>>,
    change_hooks: RefCell<Option<Rc<ChangeHooks>>>,
    replace_hooks: RefCell<Option<Rc<ReplaceHooks>>>,
    /// Puts the card whose places are shown back to Show Places.
    shown_places: Rc<RefCell<Option<Reset>>>,
}

impl ChatPane {
    pub fn new() -> Rc<Self> {
        let clear = gtk::Button::builder()
            .icon_name("edit-clear-all-symbolic")
            .tooltip_text("Clear the Conversation")
            .css_classes(["flat"])
            .build();
        // The Claude account the chat uses (see `chat::Account`).
        let accounts = gio::Menu::new();
        accounts.append(Some("Semantic Editor's Account"), Some("chat.account::app"));
        accounts.append(
            Some("Claude Code's Account"),
            Some("chat.account::claude-code"),
        );
        let account = gtk::MenuButton::builder()
            .icon_name("avatar-default-symbolic")
            .tooltip_text("Claude Account")
            .menu_model(&accounts)
            .css_classes(["flat"])
            .build();
        // The rules agreed with Claude (see `chat::Rules`), read and edited
        // in a pop-up: filled when it opens, kept when it closes.
        let rules_view = || {
            gtk::TextView::builder()
                .wrap_mode(gtk::WrapMode::WordChar)
                .top_margin(6)
                .bottom_margin(6)
                .left_margin(6)
                .right_margin(6)
                .build()
        };
        let (paper_view, all_view) = (rules_view(), rules_view());
        let rules_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .width_request(380)
            .build();
        for (title, hint, view) in [
            ("This Paper", "Saved with the paper.", &paper_view),
            ("All Papers", "Kept for every paper.", &all_view),
        ] {
            let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            heading.append(
                &gtk::Label::builder()
                    .label(title)
                    .xalign(0.0)
                    .css_classes(["heading"])
                    .build(),
            );
            heading.append(
                &gtk::Label::builder()
                    .label(hint)
                    .xalign(0.0)
                    .css_classes(["dim-label", "caption"])
                    .build(),
            );
            rules_box.append(&heading);
            rules_box.append(
                &gtk::ScrolledWindow::builder()
                    .min_content_height(140)
                    .hscrollbar_policy(gtk::PolicyType::Never)
                    .child(view)
                    .css_classes(["card"])
                    .margin_bottom(8)
                    .build(),
            );
        }
        let rules_popover = gtk::Popover::builder().child(&rules_box).build();
        let rules = gtk::MenuButton::builder()
            .label("Rules")
            .tooltip_text("Rules for Claude")
            .popover(&rules_popover)
            .css_classes(["flat"])
            .build();
        let top = gtk::Box::builder()
            .halign(gtk::Align::End)
            .margin_end(6)
            .build();
        top.append(&rules);
        top.append(&account);
        top.append(&clear);

        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(12)
            .build();
        let empty = gtk::Label::builder()
            .label("Ask Claude about the paper.\nTo ask about a part, select it and\nclick Ask Claude above it.")
            .css_classes(["dim-label"])
            .justify(gtk::Justification::Center)
            .margin_top(24)
            .build();
        list.append(&empty);
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        // The messages at their natural height, not their minimum: a
        // question's picture can shrink (to fit the width) and would
        // collapse to its frame once the conversation outgrows the pane.
        if let Some(viewport) = scroller.child().and_downcast::<gtk::Viewport>() {
            viewport.set_vscroll_policy(gtk::ScrollablePolicy::Natural);
        }
        let anchor = Rc::new(RefCell::new(Anchor::End));
        let adj = scroller.vadjustment();
        adj.connect_value_changed(glib::clone!(
            #[strong]
            anchor,
            #[weak]
            list,
            move |adj| *anchor.borrow_mut() = Anchor::of(adj, &list)
        ));
        for property in ["upper", "page-size"] {
            adj.connect_notify_local(
                Some(property),
                glib::clone!(
                    #[strong]
                    anchor,
                    #[weak]
                    list,
                    move |adj, _| {
                        let anchor = anchor.borrow().clone();
                        anchor.keep(adj, &list);
                    }
                ),
            );
        }

        let quote_picture = gtk::Picture::builder()
            .can_shrink(true)
            .content_fit(gtk::ContentFit::ScaleDown)
            .halign(gtk::Align::Start)
            .build();
        let quote_label = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(3)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption", "monospace"])
            .build();
        let quote_content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        quote_content.append(&quote_picture);
        quote_content.append(&quote_label);
        let quote_scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(200)
            .hexpand(true)
            .child(&quote_content)
            .build();
        let quote_close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Do Not Ask About This")
            .valign(gtk::Align::Start)
            .css_classes(["flat", "circular"])
            .build();
        let quote_box = gtk::Box::builder()
            .spacing(4)
            .css_classes(["remark-card"])
            .margin_start(12)
            .margin_end(12)
            .visible(false)
            .build();
        quote_box.append(&quote_scroller);
        quote_box.append(&quote_close);
        // The PDF attached, above the input.
        let attach_label = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .css_classes(["caption"])
            .build();
        let attach_close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Do Not Attach It")
            .css_classes(["flat", "circular"])
            .build();
        let attach_box = gtk::Box::builder()
            .spacing(4)
            .css_classes(["remark-card"])
            .margin_start(12)
            .margin_end(12)
            .visible(false)
            .build();
        attach_box.append(&gtk::Image::from_icon_name("mail-attachment-symbolic"));
        attach_box.append(&attach_label);
        attach_box.append(&attach_close);
        let attach = gtk::Button::builder()
            .icon_name("mail-attachment-symbolic")
            .tooltip_text("Attach a PDF (e.g. the Paper Marked Up by Hand)")
            .valign(gtk::Align::End)
            .css_classes(["flat", "circular"])
            .build();
        // As tall as its text (a fitted editor does not scroll): a long
        // question leaves less room for the conversation.
        let input = SemEditor::new();
        input.set_fit_content(true);
        input.set_submits(true);
        input.set_zoom(editor_widget::DEFAULT_ZOOM);
        input.set_hexpand(true);
        input.set_margin_start(8);
        input.set_margin_end(8);
        input.set_margin_top(8);
        input.set_margin_bottom(8);
        let input_card = gtk::Box::builder()
            .hexpand(true)
            .css_classes(["card"])
            .build();
        input_card.append(&input);
        let send = gtk::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text("Ask (Enter)")
            .valign(gtk::Align::End)
            .css_classes(["circular", "suggested-action"])
            .build();
        let row = gtk::Box::builder()
            .spacing(6)
            .margin_start(12)
            .margin_end(12)
            .build();
        row.append(&attach);
        row.append(&input_card);
        row.append(&send);
        let status = gtk::Label::builder()
            .label("Enter to ask, Shift+Enter for a new paragraph")
            .xalign(0.0)
            .wrap(true)
            .css_classes(["caption", "dim-label"])
            .hexpand(true)
            .build();
        // The account's usage limits, known once a question is answered.
        let usage = gtk::Label::builder()
            .xalign(1.0)
            .valign(gtk::Align::Start)
            .visible(false)
            .css_classes(["caption", "dim-label", "numeric"])
            .build();
        let bottom = gtk::Box::builder()
            .spacing(12)
            .margin_start(12)
            .margin_end(12)
            .margin_top(4)
            .margin_bottom(8)
            .build();
        bottom.append(&status);
        bottom.append(&usage);

        let widget = gtk::Box::new(gtk::Orientation::Vertical, 4);
        widget.append(&top);
        widget.append(&scroller);
        widget.append(&quote_box);
        widget.append(&attach_box);
        widget.append(&row);
        widget.append(&bottom);

        let this = Rc::new(Self {
            widget,
            list,
            answers: RefCell::default(),
            labels: RefCell::default(),
            zoom: Cell::new(editor_widget::DEFAULT_ZOOM),
            scroller,
            anchor,
            empty,
            quote_box,
            attachment: RefCell::default(),
            attach_box,
            attach_label,
            quote_picture,
            quote_label,
            status,
            usage,
            input,
            input_labels: RefCell::default(),
            send,
            messages: RefCell::default(),
            quote: RefCell::default(),
            quote_paintable: RefCell::default(),
            asked_paintable: RefCell::default(),
            running: RefCell::default(),
            stopped: Cell::new(false),
            checking: Cell::new(false),
            fixes: Cell::new(0),
            unfixed: RefCell::new(None),
            window: Cell::new(0),
            answer_text: RefCell::default(),
            kept: Cell::new(0),
            paper_rules: RefCell::default(),
            me: RefCell::default(),
            changes: Cell::new(0),
            saved_changes: Cell::new(0),
            on_change: RefCell::default(),
            context: RefCell::default(),
            follow: Rc::default(),
            remark_hooks: RefCell::default(),
            change_hooks: RefCell::default(),
            replace_hooks: RefCell::default(),
            shown_places: Rc::default(),
        });
        *this.me.borrow_mut() = Rc::downgrade(&this);

        let weak = Rc::downgrade(&this);
        this.send.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                match this.running.borrow().is_some() || this.checking.get() {
                    true => this.stop(),
                    false => this.ask(),
                }
            }
        });
        let weak = Rc::downgrade(&this);
        this.input.connect_submit(move |_| {
            if let Some(this) = weak.upgrade() {
                this.ask();
            }
        });
        // The paper's header and labels come with `refresh_input`.
        this.set_input("");
        let weak = Rc::downgrade(&this);
        attach_close.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.set_attachment(None);
            }
        });
        let weak = Rc::downgrade(&this);
        attach.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                glib::spawn_future_local(async move { this.choose_attachment().await });
            }
        });
        let weak = Rc::downgrade(&this);
        quote_close.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.set_quote(None, None);
            }
        });
        let weak = Rc::downgrade(&this);
        clear.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                glib::spawn_future_local(async move { this.confirm_clear().await });
            }
        });

        // The rules pop-up shows the rules as they are now (the file for
        // all papers may have changed in another window) and keeps them
        // as edited when it closes.
        let weak = Rc::downgrade(&this);
        let (paper, all) = (paper_view.clone(), all_view.clone());
        rules_popover.connect_show(move |_| {
            if let Some(this) = weak.upgrade() {
                paper.buffer().set_text(&this.paper_rules.borrow());
                all.buffer().set_text(&chat::load_all_rules());
            }
        });
        let weak = Rc::downgrade(&this);
        rules_popover.connect_closed(move |_| {
            let Some(this) = weak.upgrade() else {
                return;
            };
            let text = |view: &gtk::TextView| {
                let buffer = view.buffer();
                buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), false)
                    .to_string()
            };
            let paper = text(&paper_view);
            if paper != *this.paper_rules.borrow() {
                *this.paper_rules.borrow_mut() = paper;
                this.changed();
            }
            let all = text(&all_view);
            if all != chat::load_all_rules()
                && let Err(e) = chat::save_all_rules(&all)
            {
                this.status
                    .set_label(&format!("The rules for all papers were not saved: {e}"));
            }
        });

        // Switching account: saved for every window; the usage shown was
        // the other account's.
        let account = gio::SimpleAction::new_stateful(
            "account",
            Some(glib::VariantTy::STRING),
            &chat::Account::saved().name().to_variant(),
        );
        let weak = Rc::downgrade(&this);
        account.connect_activate(move |action, target| {
            let Some(name) = target.and_then(|t| t.get::<String>()) else {
                return;
            };
            chat::Account::from_name(&name).save();
            action.set_state(&name.to_variant());
            if let Some(this) = weak.upgrade() {
                this.usage.set_visible(false);
            }
        });
        let actions = gio::SimpleActionGroup::new();
        actions.add_action(&account);
        this.widget.insert_action_group("chat", Some(&actions));
        this
    }

    /// The window this chat is in (see [`Self::window`]).
    pub fn set_window(&self, id: u64) {
        self.window.set(id);
    }

    /// A proposal Claude made with a tool (checked; as markup, see
    /// `chat::markup`): during an answer it goes in there, after the text
    /// so far; else (Claude Code in a terminal) it shows as an answer of
    /// its own.
    pub fn propose(&self, markup: &str) {
        if self.running.borrow().is_some() {
            let mut text = self.answer_text.borrow_mut();
            text.push_str(&format!("\n{markup}\n"));
            self.kept.set(text.len());
            return;
        }
        let m = Message {
            author: Author::Claude,
            text: format!("From Claude Code:\n{markup}"),
            quote: None,
            attachment: None,
        };
        self.empty.set_visible(false);
        self.append(&m, None);
        self.messages.borrow_mut().push(m);
        self.changed();
    }

    /// The paper's header and labels to check a proposal with: the header
    /// `header` (a new one proposed) or the one proposed so far in the
    /// answer being written, else the paper's.
    pub fn check_context(&self, header: Option<&str>) -> (String, Vec<Outside>) {
        let (paper, labels) = self.paper_context();
        let text = match header {
            Some(h) => Some(format!("{}\n", h.trim_end())),
            None if self.running.borrow().is_some() => chat::parts(&self.answer_text.borrow())
                .into_iter()
                .find_map(|p| match p {
                    chat::Part::Header { text } => Some(text),
                    _ => None,
                }),
            None => None,
        };
        let header = text
            .and_then(|text| self.proposed_header(&[chat::Part::Header { text }]))
            .unwrap_or(paper);
        (header, labels)
    }

    /// Call `f` for the paper's header and labels when an answer is shown.
    pub fn connect_context(&self, f: impl Fn() -> (String, Vec<Outside>) + 'static) {
        *self.context.borrow_mut() = Some(Box::new(f));
    }

    /// Call `f` with the place of the paper a click in an answer goes to.
    pub fn connect_follow(&self, f: impl Fn(Place) + 'static) {
        *self.follow.borrow_mut() = Some(Box::new(f));
    }

    /// How remarks Claude proposes are found, added and shown.
    pub fn connect_remarks(&self, hooks: RemarkHooks) {
        *self.remark_hooks.borrow_mut() = Some(Rc::new(hooks));
    }

    /// How changes Claude proposes are read and applied.
    pub fn connect_changes(&self, hooks: ChangeHooks) {
        *self.change_hooks.borrow_mut() = Some(Rc::new(hooks));
    }

    /// How replacements Claude proposes are found and applied.
    pub fn connect_replacements(&self, hooks: ReplaceHooks) {
        *self.replace_hooks.borrow_mut() = Some(Rc::new(hooks));
    }

    /// Let the answers' references show the paper's labels as now
    /// (`labels`, asked for only when there are answers).
    pub fn refresh_labels(&self, labels: impl FnOnce() -> Vec<Outside>) {
        let answers = self.answers.borrow();
        if answers.is_empty() {
            return;
        }
        let labels = labels();
        if *self.labels.borrow() == labels {
            return;
        }
        for answer in answers.iter() {
            answer.set_outside_labels(labels.clone());
        }
        *self.labels.borrow_mut() = labels;
    }

    /// Show the answers at `zoom` (the paper's, so they are as large as it).
    pub fn set_zoom(&self, zoom: f64) {
        self.zoom.set(zoom);
        self.input.set_zoom(zoom);
        for answer in self.answers.borrow().iter() {
            answer.set_zoom(zoom);
        }
    }

    /// Start a new conversation; a running answer is stopped.
    pub fn clear(&self) {
        self.stop();
        // Its end (or its check's) then leaves this conversation alone.
        self.running.replace(None);
        self.checking.set(false);
        self.set_running(false);
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        self.answers.borrow_mut().clear();
        self.hide_places();
        self.list.append(&self.empty);
        self.empty.set_visible(true);
        self.messages.borrow_mut().clear();
        self.changed();
    }

    /// The conversation as `chat.json`, `None` if there is none.
    pub fn to_json(&self) -> Option<String> {
        chat::to_json(&self.messages.borrow())
    }

    /// Show conversation `json` (from `chat.json`) in place of this one.
    pub fn restore(&self, json: &str) -> Result<(), String> {
        let messages = chat::from_json(json)?;
        self.clear();
        self.empty.set_visible(messages.is_empty());
        for m in &messages {
            self.append(m, None);
        }
        *self.messages.borrow_mut() = messages;
        self.changed();
        Ok(())
    }

    /// The rules for this paper, as saved in its `.sem` file (`None`: there
    /// are none).
    pub fn paper_rules(&self) -> Option<String> {
        Some(self.paper_rules.borrow().clone()).filter(|r| !r.trim().is_empty())
    }

    /// The rules of a paper just opened (or none, a new one).
    pub fn set_paper_rules(&self, rules: Option<String>) {
        *self.paper_rules.borrow_mut() = rules.unwrap_or_default();
    }

    /// The rules for this paper and for all papers, as Claude gets them.
    fn rules(&self) -> chat::Rules {
        chat::Rules {
            all: chat::load_all_rules(),
            paper: self.paper_rules.borrow().clone(),
        }
    }

    /// The conversation is as saved (with the paper, or just opened).
    pub fn mark_saved(&self) {
        self.saved_changes.set(self.changes.get());
    }

    /// Whether the conversation changed since it was saved.
    pub fn is_unsaved(&self) -> bool {
        self.changes.get() != self.saved_changes.get()
    }

    /// Call `f` after each change of the conversation.
    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        *self.on_change.borrow_mut() = Some(Box::new(f));
    }

    fn changed(&self) {
        self.changes.set(self.changes.get() + 1);
        if let Some(f) = self.on_change.borrow().as_ref() {
            f();
        }
    }

    /// Stop shading a replacement's places, if any are.
    fn hide_places(&self) {
        if let Some(reset) = self.shown_places.take() {
            reset();
        }
        if let Some(hooks) = self.replace_hooks.borrow().as_ref() {
            (hooks.hide)();
        }
    }

    /// What the next question is about (the selection), shown above the
    /// input box: `picture`, its render, or else its Typst.
    pub fn set_quote(&self, quote: Option<Quote>, picture: Option<gtk::gdk::Paintable>) {
        let picture = picture.filter(|_| quote.is_some());
        self.quote_picture.set_paintable(picture.as_ref());
        self.quote_picture.set_visible(picture.is_some());
        let source = quote
            .as_ref()
            .map(|q| q.source.as_str())
            .unwrap_or_default();
        self.quote_label.set_label(source);
        self.quote_label
            .set_visible(quote.is_some() && picture.is_none());
        self.quote_box.set_visible(quote.is_some());
        *self.quote.borrow_mut() = quote;
        *self.quote_paintable.borrow_mut() = picture;
    }

    pub fn focus_input(&self) {
        self.refresh_input();
        self.input.grab_focus();
    }

    /// Put `text` (Typst) in the input box, with the paper's header and
    /// labels and the chat's text rule.
    fn set_input(&self, text: &str) {
        let (header, labels) = self.paper_context();
        let mut doc = typst_bridge::import_typ(text);
        if doc.blocks.is_empty() {
            let p = doc.paragraph(vec![]);
            doc.blocks.push(p);
        }
        doc.header = format!(
            "{header}\n{}",
            typst_bridge::snippet_rule(&self.text_color())
        );
        self.input.set_document(doc);
        self.input.set_outside_labels(labels.clone());
        *self.input_labels.borrow_mut() = labels;
    }

    /// Give the input box the paper's header and labels as now, if they
    /// changed, in place: its text and caret stay. Called by the window
    /// after each block of the paper renders, so also while the user types
    /// (replacing the box's document then put the caret back at the start).
    pub fn refresh_input(&self) {
        let (header, labels) = self.paper_context();
        let wanted = format!(
            "{header}\n{}",
            typst_bridge::snippet_rule(&self.text_color())
        );
        if self.input.header() != wanted {
            self.input.set_header(&wanted);
        }
        if *self.input_labels.borrow() != labels {
            self.input.set_outside_labels(labels.clone());
            *self.input_labels.borrow_mut() = labels;
        }
    }

    /// The input box's Typst. A copy: `SemEditor::document` borrows the
    /// editor, and holding that while setting the box's document panicked
    /// (RefCell already borrowed).
    fn input_text(&self) -> String {
        let blocks = self.input.document().blocks.clone();
        typst_bridge::fragment_source(&model::Fragment::Blocks(blocks))
    }

    /// The paper's full header and labels (empty before the window is set up).
    fn paper_context(&self) -> (String, Vec<Outside>) {
        self.context
            .borrow()
            .as_ref()
            .map(|f| f())
            .unwrap_or_default()
    }

    /// The chat's text colour (the theme's) as Typst.
    fn text_color(&self) -> String {
        let c = self.widget.color();
        let hex = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!(
            "rgb(\"#{:02x}{:02x}{:02x}\")",
            hex(c.red()),
            hex(c.green()),
            hex(c.blue())
        )
    }

    /// Ask the input box's question.
    fn ask(self: &Rc<Self>) {
        if self.running.borrow().is_some() || self.checking.get() {
            return;
        }
        self.fixes.set(0);
        self.unfixed.replace(None);
        let mut text = self.input_text().trim().to_string();
        if text.is_empty() {
            if self.attachment.borrow().is_none() {
                return;
            }
            // Just a marked-up print attached: its corrections.
            text = "Make the corrections marked in the attached PDF.".into();
        }
        let question = Message {
            author: Author::User,
            text,
            quote: self.quote.borrow().clone(),
            attachment: self.attachment.borrow().clone(),
        };
        let picture = self.quote_paintable.borrow().clone();
        let prompt = chat::prompt(&self.messages.borrow(), &question);
        self.set_input("");
        self.set_quote(None, None);
        self.set_attachment(None);
        self.append(&question, picture.as_ref());
        *self.asked_paintable.borrow_mut() = picture;
        self.empty.set_visible(false);
        self.messages.borrow_mut().push(question);
        self.changed();
        let answer = self.answer_label();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move { run(weak, prompt, answer).await });
    }

    /// Choose a PDF to attach to the next question: copied where Claude may
    /// read it (see `chat::attachments_dir`).
    async fn choose_attachment(self: Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("PDF documents"));
        filter.add_mime_type("application/pdf");
        filter.add_suffix("pdf");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title("Attach a PDF")
            .filters(&filters)
            .default_filter(&filter)
            .build();
        let window = self.widget.root().and_downcast::<gtk::Window>();
        let Ok(file) = dialog.open_future(window.as_ref()).await else {
            return;
        };
        let copied = async {
            let (bytes, _) = file
                .load_contents_future()
                .await
                .map_err(|e| e.to_string())?;
            let dir = chat::attachments_dir();
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let name = file
                .basename()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "attached.pdf".into());
            let stamp = glib::real_time();
            let path = dir.join(format!("{stamp}-{name}"));
            std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
            Ok::<_, String>(path.to_string_lossy().into_owned())
        };
        match copied.await {
            Ok(path) => {
                self.set_attachment(Some(path));
                self.focus_input();
            }
            Err(e) => {
                self.status.set_label(&format!("Could not attach it: {e}"));
            }
        }
    }

    /// Attach `path` (a copy) to the next question, or nothing.
    fn set_attachment(&self, path: Option<String>) {
        if let Some(path) = &path {
            self.attach_label.set_label(&attachment_name(path));
        }
        self.attach_box.set_visible(path.is_some());
        *self.attachment.borrow_mut() = path;
    }

    /// End the answer being written; what came so far is kept.
    fn stop(&self) {
        // While checking: the answer is shown as it is once checked.
        if self.checking.get() {
            self.stopped.set(true);
        }
        if let Some(process) = self.running.borrow().as_ref() {
            self.stopped.set(true);
            // flatpak-spawn passes the signal on to `claude`.
            process.send_signal(15);
        }
    }

    /// The answer of `process` is over: `text` is what came, `error` why it
    /// ended early. Nothing if another conversation is shown since.
    fn finish(
        self: &Rc<Self>,
        process: Option<&gio::Subprocess>,
        answer: &gtk::Label,
        text: String,
        error: Option<String>,
    ) {
        if process.is_some() && self.running.borrow().as_ref() != process {
            return;
        }
        self.running.replace(None);
        // A fix that did not come (stopped, failed): the answer sent back.
        let unfixed = self.unfixed.take();
        let text = match unfixed {
            Some(old) if text.trim().is_empty() || self.stopped.get() || error.is_some() => old,
            _ => text,
        };
        // Changes that do not compile go back to Claude first.
        if error.is_none() && !self.stopped.get() && self.fixes.get() < chat::MAX_FIXES {
            let parts = chat::parts(&text);
            let proposals = chat::proposals(&parts);
            if !proposals.is_empty() {
                self.check_answer(answer.clone(), text, &parts, proposals);
                return;
            }
        }
        self.set_running(false);
        if text.trim().is_empty() {
            // No answer: the question goes back into the input box.
            self.list.remove(answer);
            let question = self.messages.borrow_mut().pop();
            if let Some(question) = question {
                self.changed();
                if let Some(last) = self.list.last_child() {
                    self.list.remove(&last);
                }
                self.set_input(&question.text);
                let picture = self.asked_paintable.take();
                self.set_quote(question.quote, picture);
            }
            self.empty.set_visible(self.messages.borrow().is_empty());
        } else {
            self.list.remove(answer);
            let m = Message {
                author: Author::Claude,
                text: text.trim().to_string(),
                quote: None,
                attachment: None,
            };
            self.append(&m, None);
            self.messages.borrow_mut().push(m);
            self.changed();
        }
        if let Some(e) = &error {
            self.status.set_label(e);
            self.status.remove_css_class("dim-label");
            self.status.add_css_class("error");
        }
    }

    /// Compile the changes of `text` (an answer, its `parts`) off the main
    /// thread; if some fail, send it back to Claude with the errors, else
    /// show it.
    fn check_answer(
        self: &Rc<Self>,
        answer: gtk::Label,
        text: String,
        parts: &[chat::Part],
        proposals: Vec<(String, String)>,
    ) {
        self.checking.set(true);
        self.set_running(true);
        self.status.set_label("Checking the answer…");
        let (paper_header, labels) = self.paper_context();
        let header = self.proposed_header(parts).unwrap_or(paper_header);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let started = std::time::Instant::now();
            let changes = proposals.len();
            let failures = gio::spawn_blocking(move || {
                proposals
                    .into_iter()
                    .filter_map(|(head, typst)| {
                        let errors = editor_widget::check_typst(&typst, &header, &labels);
                        (!errors.is_empty()).then_some((head, errors))
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
            let check_ms = started.elapsed().as_millis() as u64;
            eprintln!(
                "chat: checking {changes} parts took {check_ms} ms, {} failed",
                failures.len()
            );
            append_log(
                &serde_json::json!({
                    "check_ms": check_ms,
                    "changes": changes,
                    "failed": failures.len(),
                })
                .to_string(),
            );
            if let Some(pane) = weak.upgrade() {
                pane.checked(answer, text, failures);
            }
        });
    }

    /// The changes of answer `text` were compiled: `failures` are those
    /// that do not, with their errors.
    fn checked(
        self: &Rc<Self>,
        answer: gtk::Label,
        text: String,
        failures: Vec<(String, Vec<String>)>,
    ) {
        if !self.checking.replace(false) {
            return; // A new conversation since.
        }
        if failures.is_empty() || self.stopped.get() {
            // Shown as it is (a stopped check: not checked again).
            self.fixes.set(chat::MAX_FIXES);
            self.finish(None, &answer, text, None);
            return;
        }
        self.fixes.set(self.fixes.get() + 1);
        let mut earlier = self.messages.borrow().clone();
        earlier.push(Message {
            author: Author::Claude,
            text: text.clone(),
            quote: None,
            attachment: None,
        });
        let request = Message {
            author: Author::User,
            text: chat::fix_request(&failures),
            quote: None,
            attachment: None,
        };
        let prompt = chat::prompt(&earlier, &request);
        self.unfixed.replace(Some(text));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move { run(weak, prompt, answer).await });
    }

    /// Show how much of the usage limits is used; when each resets in the
    /// tooltip.
    fn show_usage(&self, limits: &[chat::Limit]) {
        let resets = limits
            .iter()
            .map(|l| {
                let at = glib::DateTime::from_unix_local(l.resets_at)
                    .and_then(|t| t.format("%a %H:%M"))
                    .map(|t| t.to_string())
                    .unwrap_or_default();
                format!("{} limit resets {at}", l.name())
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.usage.set_label(&chat::usage_text(limits));
        self.usage.set_tooltip_text(Some(&resets));
        self.usage.set_visible(true);
    }

    fn set_running(&self, running: bool) {
        let (icon, tip) = match running {
            true => ("media-playback-stop-symbolic", "Stop"),
            false => ("go-up-symbolic", "Ask (Enter)"),
        };
        self.send.set_icon_name(icon);
        self.send.set_tooltip_text(Some(tip));
        if running {
            self.status.set_label("Claude is writing…");
            self.status.remove_css_class("error");
            self.status.add_css_class("dim-label");
        } else if !self.status.has_css_class("error") {
            self.status
                .set_label("Enter to ask, Shift+Enter for a new paragraph");
        }
    }

    /// Show a message at the end of the conversation; a question with the
    /// picture of what it is about, if it has one.
    fn append(&self, m: &Message, picture: Option<&gtk::gdk::Paintable>) {
        match m.author {
            Author::User => {
                let card = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .spacing(4)
                    .css_classes(["card"])
                    .build();
                if let Some(picture) = picture.filter(|_| m.quote.is_some()) {
                    let quote = gtk::Picture::builder()
                        .paintable(picture)
                        .can_shrink(true)
                        .content_fit(gtk::ContentFit::ScaleDown)
                        .halign(gtk::Align::Start)
                        .css_classes(["remark-card"])
                        .margin_start(6)
                        .margin_end(6)
                        .margin_top(6)
                        .build();
                    card.append(&quote);
                } else if let Some(q) = &m.quote {
                    let quote = gtk::Label::builder()
                        .label(&q.source)
                        .xalign(0.0)
                        .wrap(true)
                        .wrap_mode(gtk::pango::WrapMode::WordChar)
                        .lines(3)
                        .ellipsize(gtk::pango::EllipsizeMode::End)
                        .css_classes(["caption", "dim-label", "monospace"])
                        .margin_start(10)
                        .margin_end(10)
                        .margin_top(8)
                        .build();
                    card.append(&quote);
                }
                if let Some(path) = &m.attachment {
                    let name = attachment_name(path);
                    let label = gtk::Label::builder()
                        .label(format!("Attached: {name}"))
                        .xalign(0.0)
                        .ellipsize(gtk::pango::EllipsizeMode::Middle)
                        .css_classes(["caption", "dim-label"])
                        .margin_start(10)
                        .margin_end(10)
                        .margin_top(8)
                        .build();
                    card.append(&label);
                }
                let text = self.answer_editor(&m.text, None, None);
                text.set_margin_start(10);
                text.set_margin_end(10);
                let first = m.quote.is_none() && m.attachment.is_none();
                text.set_margin_top(if first { 8 } else { 0 });
                text.set_margin_bottom(8);
                card.append(&text);
                self.list.append(&card);
            }
            Author::Claude => {
                let view = self.answer_view(&m.text);
                self.list.append(&view);
            }
        }
        self.scroll_to_end();
    }

    /// An answer: its Typst shown by a read-only editor, with each remark
    /// Claude proposes as a card in its place; Copy below.
    /// The paper's full header with the header an answer proposes in it,
    /// if it proposes one: in force in the rest of the answer, so what needs
    /// it is shown (and checked) as it will be.
    fn proposed_header(&self, parts: &[chat::Part]) -> Option<String> {
        let new = parts.iter().find_map(|p| match p {
            chat::Part::Header { text } => Some(text.clone()),
            _ => None,
        })?;
        let hooks = self.change_hooks.borrow().clone()?;
        let full = self.context.borrow().as_ref()?().0;
        let old = (hooks.header)();
        Some(match full.contains(&old) && !old.is_empty() {
            true => full.replacen(&old, &new, 1),
            false => format!("{new}\n{full}"),
        })
    }

    fn answer_view(&self, text: &str) -> gtk::Box {
        let view = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let parts = chat::parts(text);
        let header = self.proposed_header(&parts);
        let header = header.as_deref();
        for part in parts {
            match part {
                chat::Part::Text(t) if t.trim().is_empty() => {}
                chat::Part::Text(t) => view.append(&self.answer_editor(&t, None, header)),
                chat::Part::Remark { block, at, text } => {
                    view.append(&self.proposal(block, at, &text, header))
                }
                chat::Part::Change { block, to, text } => {
                    view.append(&self.change(block, to, &text, header))
                }
                chat::Part::Insert { after, text } => {
                    view.append(&self.insertion(after, &text, header))
                }
                chat::Part::Header { text } => view.append(&self.header_change(&text)),
                chat::Part::File { path, text } => view.append(&self.file_change(&path, &text)),
                chat::Part::Rules { all, text } => view.append(&self.rules_change(all, &text)),
                chat::Part::Replace { about, pairs } => {
                    view.append(&self.replacement(&about, pairs))
                }
            }
        }
        let copy = gtk::Button::builder()
            .label("Copy")
            .tooltip_text("Copy the Answer as Typst")
            .halign(gtk::Align::End)
            .css_classes(["flat", "caption"])
            .build();
        let text = text.to_string();
        copy.connect_clicked(move |button| button.clipboard().set_text(&text));
        view.append(&copy);
        view
    }

    /// A remark Claude proposes, as a card like the Remarks tab's: its
    /// text, a link to its place and Add, which then becomes Show Remark.
    /// A place not in the paper has no Add and says so.
    fn proposal(
        &self,
        block: u64,
        at: Option<String>,
        text: &str,
        header: Option<&str>,
    ) -> gtk::Box {
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .css_classes(["remark-card"])
            .build();
        card.append(&self.answer_editor(text, Some(REMARK_TEXT), header));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let go = gtk::Button::builder()
            .label("Go There")
            .tooltip_text("Show Its Place in the Paper")
            .css_classes(["flat", "caption"])
            .build();
        let follow = self.follow.clone();
        go.connect_clicked(move |_| {
            if let Some(f) = follow.borrow().as_ref() {
                f(Place::Block(model::NodeId(block)));
            }
        });
        row.append(&go);
        card.append(&row);
        let Some(hooks) = self.remark_hooks.borrow().clone() else {
            return card;
        };
        if !(hooks.find)(block, at.as_deref()) {
            go.set_visible((hooks.find)(block, None));
            row.append(&note("Its place is not in the paper."));
            return card;
        }
        let add = gtk::Button::builder()
            .label("Add")
            .tooltip_text("Add to the Remarks")
            .hexpand(true)
            .halign(gtk::Align::End)
            .css_classes(["caption"])
            .build();
        let text = text.to_string();
        add.connect_clicked(move |add| {
            let Some(row) = add.parent().and_downcast::<gtk::Box>() else {
                return;
            };
            row.remove(add);
            match (hooks.add)(block, at.as_deref(), &text) {
                Some(id) => {
                    let show = gtk::Button::builder()
                        .label("Show Remark")
                        .hexpand(true)
                        .halign(gtk::Align::End)
                        .css_classes(["flat", "caption"])
                        .build();
                    let hooks = hooks.clone();
                    show.connect_clicked(move |_| (hooks.show)(id));
                    row.append(&show);
                }
                None => row.append(&note(
                    "Not added: its place is gone, or this is an old version.",
                )),
            }
        });
        row.append(&add);
        card
    }

    /// A change Claude proposes (of blocks `block` to `to`), as a card: the
    /// new version (with `header` if the answer proposes one), Go There and
    /// Apply (which then says Applied), the current version folded below.
    /// Blocks not in the paper have no Apply and say so.
    fn change(&self, block: u64, to: Option<u64>, text: &str, header: Option<&str>) -> gtk::Box {
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["card"])
            .build();
        let inner = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_start(8)
            .margin_end(8)
            .margin_top(8)
            .margin_bottom(4)
            .build();
        card.append(&inner);
        inner.append(&self.answer_editor(text, None, header));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let go = gtk::Button::builder()
            .label("Go There")
            .tooltip_text("Show the Place in the Paper")
            .css_classes(["flat", "caption"])
            .build();
        let follow = self.follow.clone();
        go.connect_clicked(move |_| {
            if let Some(f) = follow.borrow().as_ref() {
                f(Place::Block(model::NodeId(block)));
            }
        });
        row.append(&go);
        inner.append(&row);
        let Some(hooks) = self.change_hooks.borrow().clone() else {
            return card;
        };
        let Some(current) = (hooks.current)(block, to) else {
            go.set_visible((hooks.current)(block, None).is_some());
            row.append(&note("Its place is not in the paper."));
            return card;
        };
        if text.trim().is_empty() {
            row.append(&note("An empty change: nothing to apply."));
            return card;
        }
        let apply = gtk::Button::builder()
            .label("Apply")
            .tooltip_text("Replace in the Paper")
            .hexpand(true)
            .halign(gtk::Align::End)
            .css_classes(["caption"])
            .build();
        let text = text.to_string();
        apply.connect_clicked(move |apply| {
            let Some(row) = apply.parent().and_downcast::<gtk::Box>() else {
                return;
            };
            row.remove(apply);
            let done = match (hooks.apply)(block, to, &text) {
                true => "Applied (Undo takes it back).",
                false => "Not applied: its place is gone, or this is an old version.",
            };
            applied(&row, done);
        });
        row.append(&apply);
        let expander = gtk::Expander::builder()
            .label("Current Version")
            .css_classes(["caption"])
            .child(&self.answer_editor(&current, None, None))
            .build();
        inner.append(&expander);
        card
    }

    /// Blocks Claude proposes to add after block `after`, as a card: the
    /// new text, Go There (to `after`) and Add.
    fn insertion(&self, after: u64, text: &str, header: Option<&str>) -> gtk::Box {
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["card"])
            .build();
        let inner = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_start(8)
            .margin_end(8)
            .margin_top(8)
            .margin_bottom(4)
            .build();
        card.append(&inner);
        inner.append(&self.answer_editor(text, None, header));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let go = gtk::Button::builder()
            .label("Go There")
            .tooltip_text("Show Where It Goes")
            .css_classes(["flat", "caption"])
            .build();
        let follow = self.follow.clone();
        go.connect_clicked(move |_| {
            if let Some(f) = follow.borrow().as_ref() {
                f(Place::Block(model::NodeId(after)));
            }
        });
        row.append(&go);
        inner.append(&row);
        let Some(hooks) = self.change_hooks.borrow().clone() else {
            return card;
        };
        if (hooks.current)(after, None).is_none() {
            go.set_visible(false);
            row.append(&note("Its place is not in the paper."));
            return card;
        }
        let add = gtk::Button::builder()
            .label("Add")
            .tooltip_text("Add It to the Paper Here")
            .hexpand(true)
            .halign(gtk::Align::End)
            .css_classes(["caption"])
            .build();
        let text = text.to_string();
        add.connect_clicked(move |add| {
            let Some(row) = add.parent().and_downcast::<gtk::Box>() else {
                return;
            };
            row.remove(add);
            let done = match (hooks.insert)(after, &text) {
                true => "Added (Undo takes it back).",
                false => "Not added: its place is gone, or this is an old version.",
            };
            applied(&row, done);
        });
        row.append(&add);
        card
    }

    /// A new header Claude proposes, as a card (see [`Self::text_change`]).
    fn header_change(&self, text: &str) -> gtk::Box {
        let Some(hooks) = self.change_hooks.borrow().clone() else {
            return gtk::Box::new(gtk::Orientation::Vertical, 0);
        };
        let old = (hooks.header)();
        let set = move |text: &str| (hooks.set_header)(text);
        self.text_change("Header", &old, text, "Replace the Header", PAPER_NOTES, set)
    }

    /// A project file Claude rewrites, as a card (see
    /// [`Self::text_change`]); a file not there yet is new. A picture is
    /// not changed: the card says so.
    fn file_change(&self, path: &str, text: &str) -> gtk::Box {
        let Some(hooks) = self.change_hooks.borrow().clone() else {
            return gtk::Box::new(gtk::Orientation::Vertical, 0);
        };
        let Some(old) = (hooks.file)(path) else {
            let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
            card.append(&note(&format!(
                "A change of {path}, not a text file: not applied."
            )));
            return card;
        };
        let path_owned = path.to_string();
        let set = move |text: &str| (hooks.set_file)(&path_owned, text);
        self.text_change(path, &old, text, "Replace the File", PAPER_NOTES, set)
    }

    /// The rules Claude proposes (see `chat::Rules`), as a card (see
    /// [`Self::text_change`]): this paper's or those for all papers.
    fn rules_change(&self, all: bool, text: &str) -> gtk::Box {
        let me = self.me.borrow().clone();
        let (title, old) = match all {
            true => ("Rules for All Papers", chat::load_all_rules()),
            false => ("Rules for This Paper", self.paper_rules.borrow().clone()),
        };
        let set = move |text: &str| match all {
            true => chat::save_all_rules(text).is_ok(),
            false => me.upgrade().is_some_and(|me| {
                *me.paper_rules.borrow_mut() = text.to_string();
                me.changed();
                true
            }),
        };
        let notes = [
            "Applied (Rules at the top of the chat changes them).",
            "Not applied: the rules could not be saved.",
        ];
        self.text_change(title, &old, text, "Keep These Rules", notes, set)
    }

    /// A whole text Claude rewrites (the header, a file, the rules), as a
    /// card titled `title`: the lines it changes (removed ones struck out,
    /// added ones marked, a line around each change) and Apply, which calls
    /// `set`, then says `notes`' first (applied) or second (`set` failed).
    fn text_change(
        &self,
        title: &str,
        old: &str,
        text: &str,
        tooltip: &str,
        notes: [&'static str; 2],
        set: impl Fn(&str) -> bool + 'static,
    ) -> gtk::Box {
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["card"])
            .build();
        let inner = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_start(8)
            .margin_end(8)
            .margin_top(8)
            .margin_bottom(4)
            .build();
        card.append(&inner);
        let title = gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .css_classes(["caption-heading"])
            .build();
        inner.append(&title);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let lines = gtk::Label::builder()
            .use_markup(true)
            .label(diff_markup(old, text))
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .selectable(true)
            .css_classes(["monospace", "caption"])
            .build();
        inner.append(&lines);
        inner.append(&row);
        if old == text {
            row.append(&note("No change: it is already this."));
            return card;
        }
        let apply = gtk::Button::builder()
            .label("Apply")
            .tooltip_text(tooltip)
            .hexpand(true)
            .halign(gtk::Align::End)
            .css_classes(["caption"])
            .build();
        let text = text.to_string();
        apply.connect_clicked(move |apply| {
            let Some(row) = apply.parent().and_downcast::<gtk::Box>() else {
                return;
            };
            row.remove(apply);
            let [done, failed] = notes;
            applied(&row, if set(&text) { done } else { failed });
        });
        row.append(&apply);
        card
    }

    /// A replacement Claude proposes, as a card: what it does, each pair
    /// (find → replace by) with how many places it finds, the total, Show
    /// Places (shades them in the paper and adds Previous and Next; one
    /// card's at a time) and Apply All, which then says how many places it
    /// replaced and which blocks it kept (their new Typst does not import).
    fn replacement(&self, about: &str, pairs: Vec<Pair>) -> gtk::Box {
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["card"])
            .build();
        let inner = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_start(8)
            .margin_end(8)
            .margin_top(8)
            .margin_bottom(4)
            .build();
        card.append(&inner);
        let title = gtk::Label::builder()
            .label(about)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["caption-heading"])
            .build();
        inner.append(&title);
        let Some(hooks) = self.replace_hooks.borrow().clone() else {
            return card;
        };
        let places = (hooks.find)(&pairs);
        for (pair, &n) in pairs.iter().zip(&places.counts) {
            let found = match n {
                0 => "finds nothing".to_string(),
                n => count(n, "place", "places"),
            };
            let line = gtk::Label::builder()
                .use_markup(true)
                .label(format!(
                    "<tt>{}</tt> → <tt>{}</tt>   <span alpha=\"60%\">{found}</span>",
                    glib::markup_escape_text(&pair.find),
                    glib::markup_escape_text(&pair.by),
                ))
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .selectable(true)
                .css_classes(["caption"])
                .build();
            inner.append(&line);
        }
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        inner.append(&row);
        let total = places.total();
        if total == 0 {
            row.append(&note("No places in the paper."));
            return card;
        }
        row.append(&note(&format!(
            "{} in {}",
            count(total, "place", "places"),
            count(places.blocks, "block", "blocks")
        )));
        let pairs = Rc::new(pairs);
        let places_row = self.places_row(&hooks, &pairs);
        inner.insert_child_after(&places_row, Some(&row));
        let apply = gtk::Button::builder()
            .label("Apply All")
            .tooltip_text("Replace All in the Paper")
            .halign(gtk::Align::End)
            .css_classes(["caption"])
            .build();
        let follow = self.follow.clone();
        let shown = self.shown_places.clone();
        apply.connect_clicked(move |apply| {
            // Its places go with it.
            if places_row
                .last_child()
                .is_some_and(|next| next.is_visible())
            {
                if let Some(reset) = shown.take() {
                    reset();
                }
                (hooks.hide)();
            }
            places_row.set_visible(false);
            let (Some(row), Some(inner)) = (
                apply.parent().and_downcast::<gtk::Box>(),
                apply
                    .parent()
                    .and_then(|r| r.parent())
                    .and_downcast::<gtk::Box>(),
            ) else {
                return;
            };
            while let Some(child) = row.first_child() {
                row.remove(&child);
            }
            let done = (hooks.apply)(&pairs);
            let text = match done.places {
                0 => "Not applied: no places in the paper now.".to_string(),
                n => format!(
                    "Applied: {} (Undo takes it back).",
                    count(n, "place", "places")
                ),
            };
            row.append(&note(&text));
            if done.kept.is_empty() {
                return;
            }
            inner.append(&note("Kept as they were (their new Typst has errors):"));
            let kept = gtk::FlowBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .build();
            for (block, kind) in done.kept {
                let go = gtk::Button::builder()
                    .label(kind)
                    .tooltip_text("Show It in the Paper")
                    .css_classes(["flat", "caption"])
                    .build();
                let follow = follow.clone();
                go.connect_clicked(move |_| {
                    if let Some(f) = follow.borrow().as_ref() {
                        f(Place::Block(model::NodeId(block)));
                    }
                });
                kept.insert(&go, -1);
            }
            inner.append(&kept);
        });
        row.append(&apply);
        card
    }

    /// A replacement card's Show Places with Previous and Next (shown
    /// with the places), which select its places in turn.
    fn places_row(&self, hooks: &Rc<ReplaceHooks>, pairs: &Rc<Vec<Pair>>) -> gtk::Box {
        let show = gtk::Button::builder()
            .label("Show Places")
            .tooltip_text("Shade the Places in the Paper")
            .css_classes(["flat", "caption"])
            .build();
        let step = |icon: &str, tip: &str| {
            gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tip)
                .visible(false)
                .css_classes(["flat", "caption"])
                .build()
        };
        let previous = step("go-up-symbolic", "Previous Place");
        let next = step("go-down-symbolic", "Next Place");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        row.append(&show);
        row.append(&previous);
        row.append(&next);
        // The place selected last.
        let at: Rc<Cell<Option<isize>>> = Rc::default();
        let reset = {
            let (show, previous, next, at) =
                (show.clone(), previous.clone(), next.clone(), at.clone());
            move || {
                show.set_label("Show Places");
                show.set_tooltip_text(Some("Shade the Places in the Paper"));
                previous.set_visible(false);
                next.set_visible(false);
                at.set(None);
            }
        };
        let shown = self.shown_places.clone();
        let (h, p) = (hooks.clone(), pairs.clone());
        let (prev, nxt) = (previous.clone(), next.clone());
        show.connect_clicked(move |show| {
            let showing = nxt.is_visible();
            if let Some(reset) = shown.take() {
                reset();
            }
            if showing {
                (h.hide)();
                return;
            }
            (h.show)(&p, None);
            show.set_label("Hide Places");
            show.set_tooltip_text(Some("Stop Shading the Places"));
            prev.set_visible(true);
            nxt.set_visible(true);
            *shown.borrow_mut() = Some(Box::new(reset.clone()));
        });
        for (button, delta) in [(previous, -1), (next, 1)] {
            let (h, p, at) = (hooks.clone(), pairs.clone(), at.clone());
            button.connect_clicked(move |_| {
                let i = at.get().map_or(delta.min(0), |i| i + delta);
                let n = (h.show)(&p, Some(i)) as isize;
                at.set((n > 0).then(|| i.rem_euclid(n)));
            });
        }
        row
    }

    /// A read-only editor showing an answer's Typst with the paper's
    /// header (or `header`, one the answer proposes) and labels, in the
    /// chat's text colour or `color` (the chat's text rule: not justified,
    /// wide formulas scaled down). Below it, what failed to compile: the
    /// error and the Typst, so an invalid answer is not just an empty card.
    fn answer_editor(&self, text: &str, color: Option<&str>, header: Option<&str>) -> gtk::Box {
        let (paper_header, labels) = self.paper_context();
        let header = header.unwrap_or(&paper_header);
        let color = color
            .map(|c| format!("rgb(\"{c}\")"))
            .unwrap_or_else(|| self.text_color());
        let mut doc = typst_bridge::import_typ(text);
        doc.header = format!("{header}\n{}", typst_bridge::snippet_rule(&color));
        let editor = SemEditor::new();
        editor.set_fit_content(true);
        editor.set_zoom(self.zoom.get());
        editor.set_hexpand(true);
        editor.set_document(doc);
        editor.set_read_only(true);
        editor.set_outside_labels(labels.clone());
        *self.labels.borrow_mut() = labels;
        let follow = self.follow.clone();
        editor.connect_follow_outside(move |_, label| {
            if let Some(f) = follow.borrow().as_ref() {
                f(Place::Label(label.to_string()));
            }
        });
        let follow = self.follow.clone();
        editor.connect_follow_place(move |_, id| {
            if let Some(f) = follow.borrow().as_ref() {
                f(Place::Block(id));
            }
        });
        self.answers.borrow_mut().push(editor.clone());
        let view = gtk::Box::new(gtk::Orientation::Vertical, 4);
        view.append(&editor);
        view.append(&compile_errors(&editor));
        view
    }

    /// A note at the end while the answer streams in; the answer takes its
    /// place when it is all there.
    fn answer_label(&self) -> gtk::Label {
        let label = text_label("Claude is writing…");
        label.add_css_class("dim-label");
        self.list.append(&label);
        self.scroll_to_end();
        label
    }

    fn scroll_to_end(&self) {
        // Its growth (the new message laid out) keeps it there.
        *self.anchor.borrow_mut() = Anchor::End;
        let adj = self.scroller.vadjustment();
        adj.set_value(adj.upper() - adj.page_size());
    }

    async fn confirm_clear(self: Rc<Self>) {
        if self.messages.borrow().is_empty() {
            return;
        }
        let dialog = adw::AlertDialog::builder()
            .heading("Clear the Conversation?")
            .body("The chat with Claude about this document will be deleted.")
            .build();
        dialog.add_responses(&[("cancel", "_Cancel"), ("clear", "C_lear")]);
        dialog.set_response_appearance("clear", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        if dialog.choose_future(Some(&self.widget)).await == "clear" {
            self.clear();
        }
    }
}

/// A proposal's row after Apply: what came of it, on the right.
fn applied(row: &gtk::Box, text: &str) {
    let done = note(text);
    done.set_xalign(1.0);
    row.append(&done);
}

/// The lines a new header changes, as Pango markup: removed ones struck
/// out in red, added ones in green, one kept line around each change, `…`
/// for kept lines left out.
fn diff_markup(old: &str, new: &str) -> String {
    use chat::Diff;
    let lines = chat::line_diff(old, new);
    let near_change = |i: usize| {
        let lo = i.saturating_sub(1);
        let hi = (i + 1).min(lines.len() - 1);
        (lo..=hi).any(|k| lines[k].0 != Diff::Same)
    };
    let mut out = vec![];
    let mut skipped = false;
    for (i, &(diff, line)) in lines.iter().enumerate() {
        let line = glib::markup_escape_text(line);
        match diff {
            Diff::Same if !near_change(i) => {
                if !skipped {
                    out.push("<span alpha=\"50%\">…</span>".to_string());
                }
                skipped = true;
                continue;
            }
            Diff::Same => out.push(format!("<span alpha=\"60%\">  {line}</span>")),
            Diff::Added => out.push(format!(
                "<span foreground=\"#26a269\" weight=\"bold\">+ {line}</span>"
            )),
            Diff::Removed => out.push(format!(
                "<span foreground=\"#c01c28\" strikethrough=\"true\">− {line}</span>"
            )),
        }
        skipped = false;
    }
    out.join("\n")
}

/// `n` and the noun, `1 place`, `3 places`.
fn count(n: usize, one: &str, more: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        n => format!("{n} {more}"),
    }
}

/// What the conversation's view keeps showing while messages above it
/// grow (answers render after the chat is shown).
#[derive(Clone)]
enum Anchor {
    /// Its end: the newest message.
    End,
    /// A message, with the view's top this far into it (px).
    At(gtk::Widget, f64),
}

impl Anchor {
    /// What the view shows as scrolled now.
    fn of(adj: &gtk::Adjustment, list: &gtk::Box) -> Self {
        let value = adj.value();
        if value >= adj.upper() - adj.page_size() - 1.0 {
            return Anchor::End;
        }
        match message_tops(list)
            .into_iter()
            .rfind(|(_, top)| *top <= value)
        {
            Some((message, top)) => Anchor::At(message, value - top),
            None => Anchor::End,
        }
    }

    /// Scroll so the view shows this again, after the list's size changed.
    fn keep(&self, adj: &gtk::Adjustment, list: &gtk::Box) {
        match self {
            Anchor::End => adj.set_value(adj.upper() - adj.page_size()),
            Anchor::At(message, offset) => {
                if let Some((_, top)) = message_tops(list).into_iter().find(|(m, _)| m == message) {
                    adj.set_value(top + offset);
                }
            }
        }
    }
}

/// Each shown message of the list and its top (px in the list's scrolled
/// area). Measured, not allocated: the adjustment changes while the list is
/// laid out, before its messages have their new places. Minimum heights, as
/// the scrolled window gives the list its minimum height.
fn message_tops(list: &gtk::Box) -> Vec<(gtk::Widget, f64)> {
    let width = list.width();
    let mut top = f64::from(list.margin_top());
    let mut tops = vec![];
    let mut child = list.first_child();
    while let Some(message) = child {
        if message.is_visible() {
            let (height, ..) = message.measure(gtk::Orientation::Vertical, width);
            tops.push((message.clone(), top));
            top += f64::from(height + list.spacing());
        }
        child = message.next_sibling();
    }
    tops
}

/// Under an answer's editor: each block that failed to compile, its error
/// and its Typst; hidden while there are none. Follows the renders.
fn compile_errors(editor: &SemEditor) -> gtk::Box {
    let view = gtk::Box::new(gtk::Orientation::Vertical, 4);
    view.set_visible(false);
    let shown = RefCell::new(Vec::new());
    let target = view.clone();
    editor.connect_block_rendered(move |editor| {
        let errors = editor.compile_errors();
        if *shown.borrow() == errors {
            return;
        }
        while let Some(child) = target.first_child() {
            target.remove(&child);
        }
        for (source, error) in &errors {
            let message = text_label(error);
            message.add_css_class("error");
            message.add_css_class("caption");
            target.append(&message);
            let code = text_label(source);
            code.add_css_class("monospace");
            code.add_css_class("caption");
            target.append(&code);
        }
        target.set_visible(!errors.is_empty());
        *shown.borrow_mut() = errors;
    });
    view
}

/// What a card changing the paper (its header, a file) says once Apply is
/// pressed: applied, or not (`set` refused: an old version is shown).
const PAPER_NOTES: [&str; 2] = [
    "Applied (Undo takes it back).",
    "Not applied: this is an old version.",
];

/// A short dim note in a proposal's row.
fn note(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .hexpand(true)
        .css_classes(["caption", "dim-label"])
        .build()
}

fn text_label(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .selectable(true)
        .build()
}

/// Run `claude` with `prompt` and stream its answer into `answer`.
/// Write `timing` to stderr and to the timings log in the cache folder
/// (`~/.var/app/<app id>/cache/semantic-editor/chat-timings.jsonl` in the
/// Flatpak): what to measure the chat's speed by.
fn log_timing(timing: &chat::Timing) {
    eprintln!("chat: {}", timing.summary().replace('\n', "; "));
    append_log(&timing.log_line());
}

fn append_log(line: &str) {
    use std::io::Write;
    let dir = glib::user_cache_dir().join("semantic-editor");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("chat-timings.jsonl"))
    {
        let _ = writeln!(file, "{line}");
    }
}

async fn run(pane: Weak<ChatPane>, prompt: String, answer: gtk::Label) {
    let in_flatpak = std::path::Path::new("/.flatpak-info").exists();
    let window = pane.upgrade().map_or(0, |p| p.window.get());
    let rules = pane.upgrade().map(|p| p.rules()).unwrap_or_default();
    let argv = chat::command(in_flatpak, window, chat::Account::saved(), &rules);
    let argv: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    let flags = gio::SubprocessFlags::STDIN_PIPE
        | gio::SubprocessFlags::STDOUT_PIPE
        | gio::SubprocessFlags::STDERR_PIPE;
    let started = std::time::Instant::now();
    let ms = move || started.elapsed().as_millis() as u64;
    let mut timing = chat::Timing {
        prompt_bytes: prompt.len(),
        fix: pane.upgrade().map_or(0, |p| p.fixes.get()),
        ..chat::Timing::default()
    };
    let process = match gio::Subprocess::newv(&argv, flags) {
        Ok(p) => p,
        Err(e) => {
            if let Some(pane) = pane.upgrade() {
                let error = format!("Could not run Claude Code: {e}");
                pane.finish(None, &answer, String::new(), Some(error));
            }
            return;
        }
    };
    if let Some(pane) = pane.upgrade() {
        pane.running.replace(Some(process.clone()));
        pane.stopped.set(false);
        pane.set_running(true);
        if pane.fixes.get() > 0 {
            pane.status.set_label("Fixing what does not compile…");
        }
    }
    let (Some(stdin), Some(stdout), Some(stderr)) = (
        process.stdin_pipe(),
        process.stdout_pipe(),
        process.stderr_pipe(),
    ) else {
        return;
    };
    // `claude` reads all of stdin before it answers.
    let _ = stdin
        .write_all_future(prompt.into_bytes(), glib::Priority::DEFAULT)
        .await;
    let _ = stdin.close_future(glib::Priority::DEFAULT).await;

    let lines = gio::DataInputStream::new(&stdout);
    if let Some(pane) = pane.upgrade() {
        pane.answer_text.take();
        pane.kept.set(0);
    }
    let mut result: Option<Option<String>> = None;
    let mut after_tool = false;
    while let Ok(Some(line)) = lines.read_line_utf8_future(glib::Priority::DEFAULT).await {
        if timing.first_event_ms == 0 {
            timing.first_event_ms = ms();
        }
        match chat::parse_line(&line) {
            // Shown once it is all there, typeset.
            Event::Text(chunk) => {
                if std::mem::take(&mut after_tool)
                    && let Some(pane) = pane.upgrade()
                {
                    pane.status.set_label("Claude is writing…");
                }
                if let Some(pane) = pane.upgrade() {
                    let mut text = pane.answer_text.borrow_mut();
                    if text.len() == pane.kept.get() {
                        timing.first_text_ms = ms();
                    }
                    text.push_str(&chunk);
                }
            }
            Event::Done(stats) => {
                timing.done_ms = ms();
                timing.stats = stats;
                result = Some(None);
            }
            Event::Model(model) => timing.model = model,
            Event::Failed(e) => result = Some(Some(e)),
            Event::Usage(limits) => {
                if let Some(pane) = pane.upgrade() {
                    pane.show_usage(&limits);
                }
            }
            // What came since the last proposal was written before the
            // tool call ("Let me look that up."): the answer comes after
            // it. Before a proposal it stays (see `propose`).
            Event::Tool { status, proposal } => {
                after_tool = true;
                if let Some(pane) = pane.upgrade() {
                    if !proposal {
                        let kept = pane.kept.get();
                        pane.answer_text.borrow_mut().truncate(kept);
                    }
                    pane.status.set_label(&status);
                }
            }
            Event::Other => {}
        }
    }
    let errors = stderr
        .read_bytes_future(16 * 1024, glib::Priority::DEFAULT)
        .await
        .map(|b| String::from_utf8_lossy(&b).trim().to_string())
        .unwrap_or_default();
    let _ = process.wait_future().await;
    if result == Some(None) {
        log_timing(&timing);
        if let Some(pane) = pane.upgrade() {
            pane.status.set_tooltip_text(Some(&timing.summary()));
        }
    }
    let stopped = pane.upgrade().is_some_and(|p| p.stopped.get());
    let error = match result {
        Some(e) => e.map(|e| format!("Claude Code: {e}")),
        None if stopped => None,
        None if errors.is_empty() => Some("Claude Code ended without an answer.".into()),
        None => Some(format!("Claude Code: {errors}")),
    };
    if let Some(pane) = pane.upgrade() {
        let text = pane.answer_text.take();
        pane.kept.set(0);
        pane.finish(Some(&process), &answer, text, error);
    }
}

/// An attachment's name as chosen (its copy's without the time stamp).
fn attachment_name(path: &str) -> String {
    let name = std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match name.split_once('-') {
        Some((stamp, rest)) if stamp.chars().all(|c| c.is_ascii_digit()) => rest.to_string(),
        _ => name,
    }
}
