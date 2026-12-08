# Getting started: your first app

This guide takes a developer from a prepared Mac to a small iOS app that Claude wrote,
running in the iOS Simulator. It takes about 15 minutes. It is written for the
development setup; [the final product](#in-the-final-product) differs in three places.

It assumes the environment is already set up on your Mac: the `ios-dev` VM exists and is
provisioned (`README.md`, "Use (development phase)").

## How the environment is laid out

- **Two machines.** Your Mac is the host. Claude Code, Xcode and the Simulator run in a
  macOS VM, the guest. You work in the guest as the user `dev`, who is not an admin.
- **Project folders.** A project must be in `~/work` in the guest, or in a folder shared
  from the host (`/Volumes/My Shared Files/<name>`). The launchers refuse to start
  anywhere else.
- **Three commands**, all run from the project folder:

  | Command | What it does | Who runs it |
  | --- | --- | --- |
  | `claude-safe` | Claude Code in the sandbox. It can edit the project and build it. It cannot use the Simulator | You, to work with Claude |
  | `devfence-sim <scheme>` | Builds the app and runs it in the Simulator | You |
  | `devfence-test <scheme>` | Runs the unit tests in the Simulator | You |

- **Network.** The guest reaches only the hosts the policy allows, through the gateway on
  your Mac. Downloads from other places fail; that is intended.

## 1. Start a session

On the host, in the repository:

```sh
just up
```

It starts the VM, asks for your Mac password to load the firewall rules, and then runs
the gateway. Leave it running; it prints a line for every connection the guest makes.
A window with the guest's screen opens.

## 2. Open a terminal in the guest

You need the guest's desktop to see the Simulator, so use the VM window:

1. If the window shows the desktop of `admin`, choose Apple menu > Log Out.
2. Sign in as **Developer** (`dev`) with the password that was set for that user.
3. Open Terminal.

For work that needs no window, `just guest` on the host opens a terminal in the guest as
`dev` over SSH. The Simulator still runs there, but you cannot see it.

## 3. Let Claude create the app

```sh
mkdir ~/work/hello
cd ~/work/hello
claude-safe
```

The first time in a folder, Claude Code asks whether you trust it; answer yes. Then give
it the task:

```text
Create a minimal SwiftUI iOS app named Hello in this folder: an Xcode project
Hello.xcodeproj with an app target Hello, a unit test target HelloTests with one test,
and a shared scheme Hello that builds the app and runs the tests. The app shows the text
Hello and a text field for a name. There is no project generator installed, so write the
project file by hand. Then check your work with:
xcodebuild -scheme Hello -destination "generic/platform=iOS Simulator" CODE_SIGNING_ALLOWED=NO OTHER_SWIFT_FLAGS=-disable-sandbox build
```

Claude asks before it writes files or runs a command; approve each request. After about
two minutes it reports `BUILD SUCCEEDED` and the folder holds `Hello.xcodeproj`, `Hello/`
and `HelloTests/`. Leave Claude with `/exit`, or keep it open and use a second Terminal
window for the next steps.

Two details of the task matter in this environment:

- **The two build settings.** `CODE_SIGNING_ALLOWED=NO` and
  `OTHER_SWIFT_FLAGS=-disable-sandbox` are needed for every build inside the sandbox:
  there is no signing key in the guest, and a sandbox cannot start a second one.
- **No project generator.** Tools like XcodeGen are not installed, so the project file is
  written by hand.

## 4. Run the app in the Simulator

```sh
cd ~/work/hello
devfence-sim Hello
```

This builds the scheme, starts the simulator `iPhone 17` if it is not running, installs
the app and starts it. It ends with:

```text
devfence-sim: com.example.Hello is running on iPhone 17
```

Then the simulator's window opens (Device Hub in Xcode 27) and shows the app. To use
another simulator, name it: `devfence-sim Hello "iPhone 17e"`. `xcrun simctl list
devices available` lists the names.

Run `devfence-sim Hello` again after every change; it rebuilds and restarts the app.

## 5. Run the tests

```sh
devfence-test Hello
```

It ends with `** TEST SUCCEEDED **`.

## 6. Change the app

Go back to Claude (`claude-safe` in the project folder) and ask for a change, for example:

```text
Greet the person by the name in the text field, and add a test for it.
```

Then run `devfence-sim Hello` and `devfence-test Hello` again. Claude can build to check
its work, but only you can run the app and the tests in the Simulator.

## Several sessions side by side

`herdr` in the guest's Terminal gives you panes. Start `claude-safe` in a pane's project
folder as above. Do not install herdr's Claude integration
(`herdr integration install claude`): the agent must not reach herdr's control socket.

## When something does not work

| What you see | Why | What to do |
| --- | --- | --- |
| `run from inside ~/work or a VM share` | The launcher was started in another folder | `cd` into the project folder first |
| Claude says a write or a command was not permitted | A request was declined, or Claude was started with `-p`, where nobody can approve | Use an interactive `claude-safe` session and approve the requests |
| A `claude` you started directly ends at once | Only `claude-safe` starts the agent in the sandbox; a daemon ends any other | Use `claude-safe` |
| `the app runs, but this session has no desktop` | `devfence-sim` was run over SSH | Run it in Terminal in the VM window |
| A download or `git clone` fails | The host is not in the policy's allow-list | Ask for the host to be added to the policy; the gateway's output on the host names the refused host |
| A build fails on code signing | The two build settings are missing | Add them, as in step 3 |
| The app must go on an iPhone | Phones are not connected to the guest | Install from the host, from the built app |

## In the final product

- **Starting:** `devfence-up` replaces `just up`.
- **Signing in:** Claude Code uses Amazon Bedrock through the company's identity proxy,
  with your company credential. There is no token and no `/login`.
- **The guest:** the VM comes from the company's image. Nobody is signed in
  automatically; sign in as `dev` with the password you were given.
