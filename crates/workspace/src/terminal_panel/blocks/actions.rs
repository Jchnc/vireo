//! What can be done with a block: copy its parts, run it again, hide its output.

use vireo_terminal::{Block, markdown, transcript};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::{ClipboardItem, Context, WeakEntity, Window};
use vireo_ui::menu::{Menu, MenuItem};

use crate::terminal_panel::TerminalPanel;

/// What a menu of a block needs to know to say what is possible.
#[expect(
    clippy::struct_excessive_bools,
    reason = "one fact for each item that can be off"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::terminal_panel) struct Facts {
    pub id: u64,
    /// Whether the command is known.
    pub command: bool,
    /// Whether there is output.
    pub output: bool,
    /// Whether a command can be sent now.
    pub can_run: bool,
    /// Whether the output is hidden.
    pub collapsed: bool,
}

impl Facts {
    /// Whether the command can be sent again.
    pub(in crate::terminal_panel) fn runnable(self) -> bool {
        self.command && self.can_run
    }
}

impl TerminalPanel {
    pub(super) fn facts_of(&self, id: u64) -> Option<Facts> {
        let session = self.session()?;
        let frame = session.blocks.frame.as_ref()?;
        let block = &frame.blocks[frame.index_of(id)?];
        Some(Facts {
            id,
            command: block.command.is_some(),
            output: block.end > block.output_start,
            can_run: frame.can_run,
            collapsed: session.blocks.collapsed.contains(&id),
        })
    }

    fn block_of(&self, id: u64) -> Option<Block> {
        let frame = self.session()?.blocks.frame.as_ref()?;
        frame.blocks.get(frame.index_of(id)?).cloned()
    }

    /// The text the block's output shows, as it is copied.
    fn output_of(&self, block: &Block) -> String {
        self.active_terminal()
            .map(|terminal| terminal.text_of_rows(block.output_start, block.end))
            .unwrap_or_default()
    }

    fn copy_text(text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    pub(in crate::terminal_panel) fn copy_command(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(command) = self.block_of(id).and_then(|block| block.command) {
            Self::copy_text(command, cx);
        }
    }

    pub(in crate::terminal_panel) fn copy_output(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(block) = self.block_of(id) {
            Self::copy_text(self.output_of(&block), cx);
        }
    }

    /// The command with its output, as plain text.
    pub(in crate::terminal_panel) fn copy_block(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(block) = self.block_of(id) {
            let command = block.command.clone().unwrap_or_default();
            Self::copy_text(transcript(&command, &self.output_of(&block)), cx);
        }
    }

    /// The command with its output, in a fence of Markdown.
    pub(in crate::terminal_panel) fn copy_markdown(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(block) = self.block_of(id) {
            let command = block.command.clone().unwrap_or_default();
            Self::copy_text(markdown(&command, &self.output_of(&block)), cx);
        }
    }

    /// Types the command of the block at the prompt and runs it, when the shell is waiting
    /// there with nothing typed.
    pub(in crate::terminal_panel) fn run_again(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(facts) = self.facts_of(id).filter(|facts| facts.runnable()) else {
            return;
        };
        let Some(command) = self.block_of(facts.id).and_then(|block| block.command) else {
            return;
        };
        if let Some(terminal) = self.active_terminal() {
            terminal.scroll_to_bottom();
            terminal.paste(command.trim_end());
            terminal.write(b"\r");
        }
        self.blocks_typed();
        cx.notify();
    }

    /// Hides the output of the block, or shows it again.
    pub(in crate::terminal_panel) fn toggle_collapsed(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(state) = self.block_state_mut()
            && !state.collapsed.remove(&id)
        {
            state.collapsed.insert(id);
        }
        cx.notify();
    }

    /// The items for one block: what to copy, running it again, and its output.
    pub(in crate::terminal_panel) fn block_menu(
        menu: Menu,
        panel: &WeakEntity<Self>,
        facts: Facts,
    ) -> Menu {
        let id = facts.id;
        let (fold_label, fold_icon) = if facts.collapsed {
            ("Expand Output", Lucide::UnfoldVertical)
        } else {
            ("Collapse Output", Lucide::FoldVertical)
        };
        menu.item(
            MenuItem::new("Copy Command")
                .icon(Lucide::SquareTerminal)
                .disabled(!facts.command)
                .on_view(panel, focusing(move |this, cx| this.copy_command(id, cx))),
        )
        .item(
            MenuItem::new("Copy Output")
                .icon(Lucide::Copy)
                .disabled(!facts.output)
                .on_view(panel, focusing(move |this, cx| this.copy_output(id, cx))),
        )
        .item(
            MenuItem::new("Copy Block")
                .icon(Lucide::ClipboardCopy)
                .on_view(panel, focusing(move |this, cx| this.copy_block(id, cx))),
        )
        .item(
            MenuItem::new("Copy as Markdown")
                .icon(Lucide::FileCode)
                .on_view(panel, focusing(move |this, cx| this.copy_markdown(id, cx))),
        )
        .separator()
        .item(
            MenuItem::new("Run Again")
                .icon(Lucide::RotateCcw)
                .disabled(!facts.runnable())
                .on_view(panel, focusing(move |this, cx| this.run_again(id, cx))),
        )
        .item(
            MenuItem::new(fold_label)
                .icon(fold_icon)
                .disabled(!facts.output)
                .on_view(
                    panel,
                    focusing(move |this, cx| this.toggle_collapsed(id, cx)),
                ),
        )
    }
}

/// Runs `action`, then gives the terminal the focus the menu took.
fn focusing(
    action: impl Fn(&mut TerminalPanel, &mut Context<TerminalPanel>) + 'static,
) -> impl Fn(&mut TerminalPanel, &mut Window, &mut Context<TerminalPanel>) + 'static {
    move |this, window, cx| {
        action(this, cx);
        window.focus(&this.focus_handle, cx);
    }
}
