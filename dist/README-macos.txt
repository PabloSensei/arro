Arro for macOS
==============

Version: {{COMMIT}}
Date: {{DATE}}

An early preview for macOS. Arro is not ready for everyday work yet: features change,
and settings and data may move between versions. Most of Arro's code is written by AI
and reviewed by a human.

This folder holds Arro.app, this file, THIRD-PARTY.txt and NOTICE.txt. Inside the
bundle, Contents/MacOS/arro is the program, Contents/Resources/arro-mcp is the tool of
an agent outside the window, and Contents/Resources holds the language tools, the
notices, this file and the icon. There is no installer: drag Arro.app into the
Applications folder, or run it from where it is unpacked.

Using Arro from another program
-------------------------------

While a project is open, Arro shares the tools of its window with MCP clients. Settings,
Tools, AI, MCP Server shows the strings below with a copy button; Arro copies them and
runs none of them. Claude Code, in a terminal outside Arro:

  claude mcp add arro -- "/Applications/Arro.app/Contents/Resources/arro-mcp"

Codex, in ~/.codex/config.toml:

  [mcp_servers.arro]
  command = "/Applications/Arro.app/Contents/Resources/arro-mcp"

Any other MCP client, as its JSON configuration:

  {"mcpServers": {"arro": {"command": "/Applications/Arro.app/Contents/Resources/arro-mcp"}}}

The client starts arro-mcp in the folder of the project, and the shim finds the window
whose project root holds that folder. Arro leaves the entry point in
~/Library/Application Support/Arro/mcp and removes it when the window closes; only the
user may read it. An entry of a window that is no longer running is ignored.

The first start of a build without a signature of an Apple developer
--------------------------------------------------------------------

The builds here are signed ad hoc: macOS accepts the program, but it cannot prove who
built it, and Gatekeeper stops the first start with a message that Arro cannot be
opened because the developer cannot be verified. That is expected for a preview.

To open it once:

  1. Open the folder with Arro.app in the Finder.
  2. Control-click Arro.app (or right-click it) and choose Open.
  3. In the dialog choose Open again.

macOS remembers the choice for this copy of the bundle. The same from a terminal:

  xattr -dr com.apple.quarantine /Applications/Arro.app

Do this only for a build you downloaded from a place you trust. Nothing has to be
turned off in System Settings for the whole system.

What you need besides this bundle
---------------------------------

Arro edits Java without a JDK: arro-jls, the language server, is inside the bundle
and runs without a JVM. A project JDK, from 8 to 25, is needed to build, run, test
and debug the project.

Arro looks for the project JDK in /Library/Java/JavaVirtualMachines, the folders of
Temurin and Corretto there, then JAVA_HOME. The version is read from the release file
at the root of the JDK. IDE_JAVA_HOME names the project JDK directly and wins over the
search. Without a JDK, the editor, search, the project and the terminal work; building,
running and debugging need a project JDK.

The language server lives in

  Arro.app/Contents/Resources/tools/arro-jls
  Arro.app/Contents/Resources/tools/arro-jls-LICENSE.txt

Arro finds it in the resources of the bundle or by IDE_ARRO_JLS.

Starting
--------

  open Arro.app                      the welcome screen;
  open Arro.app --args /work/shop    a project folder;
  open Arro.app --args /work/shop/src/Main.java
                                     a file in its folder.

Variables that Arro reads:

  IDE_ARRO_JLS           the arro-jls executable;
  IDE_JAVA_HOME          the project's JDK;
  JAVA_HOME              the project's JDK, used when nothing else is found.

Keys
----

The keymap follows the IntelliJ IDEA keymap of macOS: Command where IDEA uses Command,
Control where IDEA keeps it.

  Cmd+C, Cmd+V, Cmd+X   Copy, Paste, Cut
  Cmd+Z, Shift+Cmd+Z    Undo, Redo
  Cmd+S                 Save All
  Cmd+O                 Go to Class
  Shift+Cmd+O           Go to File
  Cmd+E                 Recent Files
  Cmd+B                 Go to Declaration
  Cmd+N                 Generate
  Cmd+F, Cmd+R          Find, Replace
  Shift+Cmd+F           Find in Files
  Ctrl+Space            Code Completion
  Ctrl+Alt+O            Optimize Imports
  Cmd+Alt+L             Reformat Code
  Option+Return         Show Intention Actions
  Cmd+/                 Comment by Line Comment
  Cmd+Q                 Quit Arro

Where the files of Arro live
----------------------------

Settings and state are in ~/Library/Application Support/Arro, and the logs and crash
reports are in its logs folder:

  panic-<milliseconds>.log   a panic, with the message and the stack;
  crash-signals.log          a fatal signal, such as a segmentation fault.

When Arro crashes, send the newest log and say what you did just before the crash.
Report problems and ideas at https://github.com/PabloSensei/arro/issues.

Licenses and third-party components
-----------------------------------

Arro is free software under the GNU General Public License, version 3 or later;
LICENSE.txt holds its text, and the source is at https://github.com/PabloSensei/arro.
THIRD-PARTY.txt lists the crates with their versions and licenses. The bundled
language server Contents/Resources/tools/arro-jls (GPL-3.0-or-later) is listed there
with a link to its source, and its license text is in
Contents/Resources/tools/arro-jls-LICENSE.txt. NOTICE.txt holds that text, the JaCoCo
and ASM notices of the coverage report helper, the Lucide license for the icons, the
intellij-community notice for the default keymap and the OFL texts of the Inter and
JetBrains Mono fonts.

IntelliJ IDEA and JetBrains are trademarks of JetBrains s.r.o. Arro is not affiliated
with JetBrains; the bundle contains no JetBrains or IntelliJ IDEA logos.
