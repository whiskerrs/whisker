package rs.whisker.module

import android.content.Context

/** What a module's class receives when Rust creates it. */
public class ModuleContext(public val applicationContext: Context)

/** The base of every class generated for a `#[whisker::module]`. */
public abstract class ModuleObject {
    /** Releases what the object holds. Runs once, whichever side ends the object. */
    public abstract fun close()
}
