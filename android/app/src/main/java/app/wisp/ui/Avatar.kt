package app.wisp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.wisp.avatarColour
import app.wisp.initials

/** A profile's colour and initials, as on desktop. Asleep profiles go grey. */
@Composable
fun Avatar(name: String, awake: Boolean, size: Dp = 28.dp) {
    val bg = if (awake) Color(avatarColour(name)) else MaterialTheme.colorScheme.surfaceVariant
    val fg = if (awake) Color.White else MaterialTheme.colorScheme.onSurfaceVariant
    Box(Modifier.size(size).background(bg, CircleShape), contentAlignment = Alignment.Center) {
        Text(initials(name), color = fg, fontSize = (size.value * 0.4f).sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
    }
}
