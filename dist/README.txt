Arro
====

Version: {{COMMIT}}
Date: {{DATE}}

An early preview for Windows 11 x86-64. Arro is not ready for everyday work yet:
features change, and settings and data may move between versions. Most of Arro's
code is written by AI and reviewed by a human.

This folder holds arro.exe, arro-mcp.exe, helpers/, tools/, this file,
THIRD-PARTY.txt and NOTICE.txt. There is no installer: unpack the folder anywhere.
Arro keeps its settings, plugins, state, caches and logs outside this folder, in
%APPDATA%\Arro and %LOCALAPPDATA%\Arro.

What is in the folder
---------------------

  arro.exe         the Arro program; it finds arro-jls and a project JDK itself;
  arro-mcp.exe     the tools of Arro for an agent outside the window, over MCP;
  helpers/         jar files for the project's JVM: maven-ext.jar and ide-test-listener.jar;
  tools/           arro-jls 0.3.0, the Java language server, and its license;
  README.txt       this file;
  THIRD-PARTY.txt  the third-party crates and their licenses;
  NOTICE.txt       notices and license texts of third-party components.

Using Arro from another program
-------------------------------

While a project is open, Arro shares the tools of its window with MCP clients: the file
of the editor, the symbols, the diagnostics and the debug state. Settings, Tools, AI,
MCP Server shows the strings below with a copy button; Arro copies them and runs none of
them. Claude Code, in a terminal outside Arro:

  claude mcp add arro -- "<this folder>\arro-mcp.exe"

Codex, in ~/.codex/config.toml (the backslashes are escaped there):

  [mcp_servers.arro]
  command = "<this folder>\\arro-mcp.exe"

Any other MCP client, as its JSON configuration:

  {"mcpServers": {"arro": {"command": "<this folder>\\arro-mcp.exe"}}}

The client starts arro-mcp.exe in the folder of the project, and the shim finds the
window whose project root holds that folder. Arro leaves the entry point in
%LOCALAPPDATA%\Arro\mcp and removes it when the window closes; only the user may read
it. An entry of a window that is no longer running is ignored. `arro-mcp` speaks stdio
to the client and the loopback to Arro, and it needs no variable when it starts in the
project folder.

When conpty.dll and OpenConsole.exe sit next to arro.exe and match the pinned hashes
(conpty.lock in the sources), the terminal uses that ConPTY; otherwise it uses the
system ConPTY. These two files are left out of the archive when they were not present
at build time.

What you need besides this folder
---------------------------------

Arro edits Java without a JDK: arro-jls, the language server, is inside tools\ and
runs without a JVM. A project JDK, from 8 to 25, is needed to build, run, test and
debug the project.

Arro looks for the project JDK in this order: IDE_JAVA_HOME, the newest JDK installed
under C:\Program Files\Amazon Corretto, C:\Program Files\Java,
C:\Program Files\Eclipse Adoptium and %LOCALAPPDATA%\Programs, then JAVA_HOME. The
version is read from the release file at the root of the JDK. Without a JDK, the
editor, search, the project and the terminal work; building, running and debugging
need a project JDK. Arro does not change JAVA_HOME: the project's Maven and Gradle see
it as it is.

The language server lives in

  tools\arro-jls.exe
  tools\arro-jls-LICENSE.txt

arro.exe finds it next to itself, in tools\ next to arro.exe, or by IDE_ARRO_JLS.

Starting
--------

  arro.exe                    open the welcome screen; a double click works too;
  arro.exe C:\work\shop       open a project folder;
  arro.exe C:\work\shop\src\Main.java
                              open a file in its folder.

Variables that Arro reads:

  IDE_ARRO_JLS           the arro-jls executable;
  IDE_JAVA_HOME          the project's JDK;
  JAVA_HOME              the project's JDK, used when nothing else is found.

Features
--------

Window and project:

  * a welcome screen with recent projects, opening a folder, creating a Maven or
    Gradle project and cloning from version control;
  * the project tree: new files, folders, Java classes, interfaces, enums, records
    and packages, rename and delete, select the current file;
  * tabs, split groups, closing and reopening tabs;
  * Project, Commit, Structure, Terminal, Run, Debug, Problems, Usages, TODO,
    Services, Tasks and AI Assistant panels, which can be moved and resized;
  * themes, settings, user plugins and the local history of files.

Search and navigation:

  * Search Everywhere over files, classes, symbols and actions;
  * Go to File, Go to Class, Go to Symbol, Find Action, Recent Files, Switcher;
  * Find in Files and Replace in Files, File Structure, Back and Forward,
    Recent Locations.

Editor:

  * tree-sitter highlighting, auto-indent, folding, soft wrap and whitespace;
  * multiple carets, select next occurrence, move and duplicate lines, comments,
    bookmarks;
  * find and replace in a file, go to line, live templates;
  * completion, parameter info, hover, go to declaration and implementation,
    diagnostics, intentions, rename, find usages, refactorings and formatting
    through arro-jls;
  * delayed saving and undo/redo with grouped edits.

Build, run and debug:

  * Maven and Gradle: project sync, tasks, running the application and tests;
  * Run Test at Caret, Rerun Failed Tests, a console with ANSI colors;
  * breakpoints with conditions and hit counts, step over/into/out, resume,
    evaluate, Attach to JVM and the breakpoint list.

Git, terminal and services:

  * changes, commit, push, update project, revert, branches and history;
  * a built-in ConPTY terminal;
  * a Docker panel with containers and logs;
  * Problems, Usages, TODO, Structure and local history.

Keys
----

The default keymap follows IntelliJ IDEA, so moving over is easy.

Window and panels:

  Alt+1                  Project
  Alt+2                  Bookmarks
  Alt+3                  Usages
  Alt+4                  Run
  Alt+5                  Debug
  Alt+6                  Problems
  Alt+7                  Structure
  Alt+8                  Services
  Alt+0                  Commit
  Alt+F12                Terminal
  Ctrl+Alt+S             Settings
  Ctrl+Alt+T             in the editor Surround With (live templates),
                         elsewhere Toggle Theme
  Ctrl+F4                Close Tab
  Ctrl+Shift+T           Reopen Tab
  Alt+Left, Alt+Right    Previous/Next Tab
  Ctrl+Alt+Shift+Left    Focus Previous Group
  Ctrl+Alt+Shift+Right   Focus Next Group
  F2, Shift+F2           Next/Previous Problem
  Alt+F1                 Select in Project

Search and navigation:

  Double Shift           Search Everywhere
  Double Ctrl            Run Anything
  Ctrl+Shift+N           Go to File
  Ctrl+N                 Go to Class
  Ctrl+Alt+Shift+N       Go to Symbol
  Ctrl+Shift+A           Find Action
  Ctrl+E                 Recent Files
  Ctrl+Tab               Switcher
  Ctrl+Shift+E           Recent Locations
  Ctrl+Shift+F           Find in Files
  Ctrl+Shift+R           Replace in Files
  Ctrl+F12               File Structure
  Ctrl+Alt+Left          Back
  Ctrl+Alt+Right         Forward

Editor:

  Ctrl+Space             Code Completion
  Ctrl+P                 Parameter Info
  Ctrl+B                 Go to Declaration
  Ctrl+Alt+B             Go to Implementation
  Ctrl+Q                 Quick Documentation
  Alt+Enter              Show Intention Actions
  Ctrl+F                 Find
  Ctrl+R                 Replace
  F3, Shift+F3           Find Next/Previous
  Ctrl+G                 Go to Line
  Ctrl+S                 Save All
  Ctrl+Z, Ctrl+Shift+Z   Undo/Redo
  Ctrl+D                 Duplicate Line
  Ctrl+Y                 Delete Line
  Alt+Shift+Up/Down      Move Line Up/Down
  Ctrl+/                 Comment by Line Comment
  Ctrl+Shift+/           Comment by Block Comment
  Ctrl+W, Ctrl+Shift+W   Extend/Shrink Selection
  Alt+J, Alt+Shift+J     Select/Unselect Occurrence
  Ctrl+Alt+Shift+J       Select All Occurrences
  Alt+Shift+Insert       Column Mode
  Ctrl+Shift+V           Paste History
  Ctrl+Shift+Enter       Complete Statement
  Ctrl+J                 Insert Live Template
  F11                    Toggle Bookmark
  Ctrl+F11               Toggle Bookmark with Mnemonic
  Shift+F11              Show Bookmarks
  Ctrl+Alt+L             Reformat Code
  Ctrl+Alt+O             Optimize Imports

Java and refactorings:

  Alt+F7                 Find Usages
  Shift+F6               Rename
  Ctrl+Alt+M             Extract Method
  Ctrl+Alt+V             Introduce Variable
  Ctrl+Alt+F             Introduce Field
  Ctrl+Alt+C             Introduce Constant
  Ctrl+Alt+P             Introduce Parameter
  Ctrl+Alt+N             Inline
  Ctrl+Alt+Shift+T       Refactorings
  F6                     Move
  Ctrl+F6                Change Signature
  Alt+Insert             Generate
  Ctrl+Shift+P           Expression Type
  Ctrl+U                 Go to Super Method
  Ctrl+H                 Type Hierarchy

Run and debug:

  Shift+F10              Run
  Shift+F9               Debug
  Ctrl+Shift+F10         Run Test at Caret
  F8                     Step Over
  F7                     Step Into
  Shift+F8               Step Out
  F9                     Resume
  Alt+F8                 Evaluate
  Ctrl+F8                Toggle Breakpoint
  Ctrl+Shift+F8          View Breakpoints
  Ctrl+F2                Stop

Git:

  Ctrl+K                 Commit
  Ctrl+Shift+K           Push Changes
  Ctrl+T                 Update Project
  Ctrl+Alt+Z             Revert Change

Licenses and third-party components
-----------------------------------

Arro is free software under the GNU General Public License, version 3 or later;
LICENSE.txt holds its text, and the source is at https://github.com/PabloSensei/arro.
THIRD-PARTY.txt lists the crates with their versions and licenses. The bundled
language server tools\arro-jls.exe (GPL-3.0-or-later) is listed there with a link to
its source, and its license text is in tools\arro-jls-LICENSE.txt. NOTICE.txt holds
that text, the JaCoCo and ASM notices of the coverage report helper, the Lucide
license for the icons, the intellij-community notice for the default keymap, the OFL
texts of the Inter and JetBrains Mono fonts and, when conpty.dll and OpenConsole.exe
are shipped, the MIT license of Windows Terminal.

IntelliJ IDEA and JetBrains are trademarks of JetBrains s.r.o. Arro is not affiliated
with JetBrains; the build contains no JetBrains or IntelliJ IDEA logos.

Logs and crash reports
----------------------

Arro writes its logs to %LOCALAPPDATA%\Arro\logs. When the program ends unexpectedly,
the newest file there is what names the reason:

  panic-<milliseconds>.log   a panic, with the message and the stack;
  crash-<milliseconds>.log   an access violation, a stack overflow or an abort;
  crash-<milliseconds>.dmp   a minidump for the same crash.

The first lines of a panic or crash log hold the version, the build commit and the
Windows version, so the log can be matched with the build that wrote it. When Arro
crashes, send the newest panic-*.log or crash-*.log together with the matching
crash-*.dmp, when it exists, and say what you did just before the crash. Do not send
the whole folder: the logs of older crashes are not needed.

Report problems and ideas at https://github.com/PabloSensei/arro/issues.
