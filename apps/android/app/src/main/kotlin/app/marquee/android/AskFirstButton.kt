package app.marquee.android

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.graphics.vector.ImageVector
import app.marquee.design.ConfirmSheet
import app.marquee.design.SecondaryButton

/**
 * A button whose action cannot be taken back in one press (plans/tv-dpad.md A3): with [ask] it opens a [ConfirmSheet]
 * first, [title] and its [lines], Cancel focused on a TV, and the focus comes back to the button when the sheet
 * closes; without it, it acts at once. [label] is the button's word and the sheet's confirm.
 */
@Composable
internal fun AskFirstButton(
    label: String,
    title: String,
    lines: List<String>,
    cancel: String,
    onConfirm: () -> Unit,
    modifier: Modifier = Modifier,
    ask: Boolean = true,
    icon: ImageVector? = null,
    busy: Boolean = false,
    focusRequester: FocusRequester? = null,
) {
    val opener = focusRequester ?: remember { FocusRequester() }
    var asking by remember { mutableStateOf(false) }
    SecondaryButton(
        label,
        { if (ask) asking = true else onConfirm() },
        modifier,
        icon = icon,
        busy = busy,
        focusRequester = opener,
    )
    if (asking) {
        ConfirmSheet(
            title,
            lines,
            label,
            cancel,
            onConfirm = {
                asking = false
                onConfirm()
            },
            onCancel = { asking = false },
            opener = opener,
        )
    }
}
