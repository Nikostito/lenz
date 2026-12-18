# Running and debugging Ruby

Lenz Code runs a Rails app (or a Rake task, a Ruby script, any command) from **Run Configurations**, and debugs it
with breakpoints, stepping, the call stack, variables, watches and an evaluation console, in both the desktop and the
terminal editor. Debugging uses Ruby's own [`debug` gem](https://github.com/ruby/debug) (`rdbg`), which Rails 7 and
later put in every new app's Gemfile: Lenz starts your program under it and talks to it over the Debug Adapter
Protocol. Nothing of this runs, or takes memory, until you first choose Run or Debug.

Linux and macOS (the program runs in a terminal tab); native macOS is unverified.

## Run Configurations

**Run → Run…** (Alt+Shift+F10) and **Run → Debug…** (Alt+Shift+F9) list the project's configurations; type to filter,
Enter to start one. A Rails app (an executable `bin/rails`) offers **Rails server** and **Rails console** with no
setup, and the list ends with the open Ruby file as a script (also **Run Current File** / **Debug Current File**).

**Run → Edit Run Configurations** opens the project's `.lenz/run.toml`, creating it with the detected ones as an
example. Each configuration is a `[[configuration]]` table:

```toml
[[configuration]]
name = "Rails server on 4000"
kind = "rails-server"            # rails-server, rails-console, rake, ruby, command
args = ["-p", "4000"]
env = { RAILS_ENV = "development" }

[[configuration]]
name = "Seed"
kind = "rake"
task = "db:seed"                 # rake: task; ruby: script = "bin/x.rb"; command: program = "bin/dev"
cwd = "engines/billing"          # optional, inside the project
```

A configuration in the file with a detected one's name replaces it. A mistake in the file is said when you open
Run… or Debug…, and the detected configurations stay available. Lenz never writes the file except to create it.

The program runs in the **Run** terminal tab, with the Ruby the project's Ruby LSP uses (`providers.ruby-lsp`, as for
[test runs](testing.md)), Bundler's executables through the bundle, and Spring disabled. One configuration runs at a
time: **Stop Run or Debug** (Ctrl+Shift+F2) stops it, the tab's own Stop does too, and **Rerun Last Configuration**
(Ctrl+F5) starts it again, run or debugged as before.

## Breakpoints

A Ruby file has a narrow **breakpoint column** at the left of its gutter (any other file gets one once it has a
breakpoint). Click it, or press **Toggle Breakpoint** (Ctrl+F8) on the caret's line, to add or remove a breakpoint.

| Mark | Meaning |
| --- | --- |
| ● (red) | A breakpoint |
| ● (faded) | Not set yet: its file is not loaded (Rails loads files on first use), or the line has no code |
| ◆ | A breakpoint with a condition, or a logpoint |
| ○ | A disabled breakpoint |
| ➤ (accent) | Where the program is stopped (over the breakpoint's dot when it is on one) |

Breakpoints follow their lines as you edit, and find their lines again by their text when the file changes on
disk. Set them before Debug or while it runs: they are sent at once. They are saved for the project (beside its
bookmarks, in Lenz's state folder) and come back when it opens again. **Remove All Breakpoints** clears them.

On the caret's line, **Set Breakpoint Condition…** (Ctrl+Shift+F8) asks for a Ruby condition: the debugger stops
there only when it is true. **Set Logpoint…** asks for a message, `{expressions}` in braces, that the debugger prints
to the console instead of stopping. Both add the breakpoint when the line has none, offer the current text again,
and have a row that removes it. **Enable / Disable Breakpoint** keeps a breakpoint in place without sending it.
**Show Debugger** lists every breakpoint (with no debug session too); Enter on one opens its line.

**Stop on Exceptions** (a remembered toggle) stops wherever any exception is raised. `binding.break` and
`debugger` in your code stop too.

## Debugging

![Lenz Code stopped in a Rails controller after Step Over: the breakpoint on line 7, the execution point on line 8, the debug view with the variables and frames, the Rails log in the Run tab, and an evaluation's answer in the status bar](../images/code-debugger.png)

Choose **Debug…** and a configuration (or **Debug Current File**, or **Debug Test at Caret**, which runs the test
runner's own command under the debugger and still records the test's result). The program starts in the Run tab;
Lenz connects and the program runs until a breakpoint. Then:

- the editor opens the stopped line, and the **debug view** opens in the results panel;
- the debug view lists the **variables** of the selected frame (Enter or a click opens and closes one; the first
  scope starts open, and what you open stays open at the next stop), **watches**, the **frames** of the stopped
  thread (Enter or a click on one shows its variables and opens its line; runs of frames outside the project, Rails'
  and gems', fold into one row that Enter shows), the breakpoints, and the **console**;
- the keys go to the stopped line, also from a focused terminal tab;
- the lines above the stop show the values of the locals they name after their text (`count = 1`), as RubyMine's
  inline debugger does (up to 40 lines above, four values a line);
- the panel's heading buttons are the controls that apply now: **Resume**, **Pause**, **Over**, **Into**, **Out**,
  **Evaluate…**, **Watch…** and **Stop**.

| Command | IntelliJ preset | VS Code preset |
| --- | --- | --- |
| Resume Program | F9 | Ctrl+F9 |
| Step Over | F6 | F6 |
| Step Into | F7 | F7 |
| Step Out | Shift+F7 | Shift+F7 |
| Run to Cursor | Alt+F9 | menu |
| Toggle Breakpoint | Ctrl+F8 | F9 |
| Evaluate Expression… | Alt+F8 | Alt+F8 |
| Pause Program, Add Watch…, Show Debugger | menu | menu |

RubyMine's F8 and Shift+F8 (Step Over, Step Out) are Next and Previous Problem in Lenz, so stepping uses F6, F7 and
Shift+F7; rebind them in **Keymap…** if you like. The step and resume keys also work while the terminal has the keys
(a debugged server's log is there).

**Evaluate Expression…** asks for a Ruby expression and evaluates it in the selected frame; the answer shows in the
status bar and in the console, and your earlier expressions are offered below what you type. It can change state (`user.name = "x"`), and a
line starting with `,` is one of the debug gem's own commands (`,info`, `,help`). **Add Watch…** adds an expression
the debugger evaluates at every stop; **Remove Watch** removes the one selected in the debug view. Step Out stops on the method's return, showing its value (the debug gem's
`finish`); Step Over from there returns to the caller.

**Run to Cursor** (Alt+F9) continues to the caret's line, through a breakpoint there that lasts until the next stop.

**Attach to Debugger…** (Debug menu) lists the Ruby programs on this machine that serve the debug gem, by process and
command line, and attaches to the one you choose; the program keeps running until a breakpoint. Start a program for
it with `rdbg --open` (`bundle exec rdbg --open -n -c -- bin/rails server`), or with `RUBY_DEBUG_OPEN=true` in its
environment, which is how a server started by `bin/dev` (Foreman) is debugged: put `RUBY_DEBUG_OPEN=true` before
`bin/rails server` in `Procfile.dev`. **Stop** detaches; the program goes on.

**Stop** ends a debugged program through the debugger (no question asked). The debug view stays after the program
ends, with its console, until the next Debug; **Show Debugger** brings it back after another list replaced it.

## Requirements and limits

- The bundle must include the `debug` gem (Rails 7+ apps do): Debug says so when `Gemfile.lock` lacks it. Without a
  Gemfile, the `rdbg` on the Ruby's PATH is used. Ruby 3.1 or later is tested; the gem supports 2.7.
- Puma in cluster mode (`workers` above 0) is not supported: breakpoint changes do not reach every worker. Rails'
  development `puma.rb` runs single mode.
- Not yet: attaching to a container or another machine (TCP with path mapping), hover evaluation, choosing another thread, hit-count conditions, and run configuration forms (edit the file). Breakpoints moved by typing are saved with the next breakpoint change (their line's text
  finds them again either way); two windows on one project save over each other's breakpoints.
- The protocol findings behind this, with measurements, are in
  [the research note](../research/ruby-debugger-dap.md); startup, input, idle and memory against the release before
  this work are in [the performance comparison](../research/ruby-debugger-performance.md) (no measurable change).
