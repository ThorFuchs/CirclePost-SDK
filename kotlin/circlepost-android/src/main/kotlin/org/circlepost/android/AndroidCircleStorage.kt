// Where CirclePost state lives on Android: under `noBackupFilesDir`, which is
// excluded from cloud backup and device transfer. Restored MLS state is not
// qualified (CP-MLS-001), and a restored key file could not be decrypted.
package org.circlepost.android

import android.content.Context
import java.io.File
import org.circlepost.CircleStorage
import org.circlepost.mls.CircleMls

public object AndroidCircleStorage {
    /** The directory of all CirclePost state of this app. */
    public fun directory(context: Context): File = File(context.noBackupFilesDir, "circlepost")

    /** Opens (or creates) the engine database. Blocks on storage: call it from a background dispatcher. */
    public fun openEngine(context: Context): CircleMls = CircleStorage.openEngine(directory(context))
}
