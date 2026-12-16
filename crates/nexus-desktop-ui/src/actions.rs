//! Window actions that the workspace and its side tools both use: the browser answers Back and Forward, the terminal
//! and the editor tabs dispatch Add selection to chat, and the browser's console row dispatches Toggle terminal. Each
//! keeps its `workspace::` or `ide::` name, so key bindings and the keymap file still find it.

use gpui_kit::*;

// Back and forward in the window's history, as the title bar's arrows (`BACK_HINT`, `FORWARD_HINT`). Over the session
// browser, the page's history. Named actions, so a changed shortcut can bind them.
actions!(workspace, [GoBack, GoForward]);
// Show or hide the terminal in the side pane.
actions!(workspace, [ToggleTerminal]);
// Send the selection in an editor tab or a terminal to the chat as context.
actions!(ide, [AddSelectionToChat]);
