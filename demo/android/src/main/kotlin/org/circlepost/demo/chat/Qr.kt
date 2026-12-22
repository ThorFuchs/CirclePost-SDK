package org.circlepost.demo.chat

import android.graphics.Bitmap
import android.graphics.Color
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions

@Composable
fun QrCode(text: String) {
    val image = remember(text) {
        // One pixel per module, with the quiet zone; scaled up without smoothing.
        val bits = QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, 0, 0, mapOf(EncodeHintType.MARGIN to 4))
        val pixels = IntArray(bits.width * bits.height) { if (bits[it % bits.width, it / bits.width]) Color.BLACK else Color.WHITE }
        Bitmap.createBitmap(pixels, bits.width, bits.height, Bitmap.Config.ARGB_8888).asImageBitmap()
    }
    Image(image, "QR-Code", Modifier.fillMaxWidth().aspectRatio(1f), filterQuality = FilterQuality.None)
}

/** Opens the camera for one QR code; it asks for the camera permission itself. */
@Composable
fun ScanButton(label: String, scanned: (String) -> Unit) {
    val scanner = rememberLauncherForActivityResult(ScanContract()) { result -> result.contents?.let(scanned) }
    Button({
        scanner.launch(ScanOptions().setDesiredBarcodeFormats(ScanOptions.QR_CODE).setBeepEnabled(false).setOrientationLocked(false).setPrompt(""))
    }, Modifier.fillMaxWidth()) { Text(label) }
}
