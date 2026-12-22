// Where the circlepost-mls engine database lives. The file keeps its original
// name `circle-mls.sqlite`, so that existing installs keep their state.
//
// The database holds live MLS secrets, cursors and pending records. It must
// never come back from a backup or move to another device: a restored MLS
// state would reuse key material and contradict the log (CP-MLS-001; restore
// is not qualified). On Android pass a directory under
// `Context.getNoBackupFilesDir()`; on another JVM host keep the directory out
// of backups yourself.
package org.circlepost

import java.io.File
import java.nio.file.Files
import org.circlepost.mls.CircleMls

public object CircleStorage {
    /** File name of the engine database inside its directory. */
    public const val DATABASE_NAME: String = "circle-mls.sqlite"

    /** Opens (or creates) the engine database in [directory], which is created if needed. */
    public fun openEngine(directory: File): CircleMls {
        Files.createDirectories(directory.toPath())
        return CircleMls.open(File(directory, DATABASE_NAME).path)
    }
}
