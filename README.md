<h1 align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="website/static/header-dark.webp">
  <img src="website/static/header.webp" width="100%" alt="Sideporch: team chat on your own server, with no bill per person. A chat window with a ranked poll stands on a porch at dusk.">
</picture>
</h1>

<p align="center">
<a href="https://sideporch.app">Website</a> ·
<a href="https://sideporch-demo.fly.dev">Live demo</a> ·
<a href="https://sideporch.app/docs/">Documentation</a> ·
<a href="#install">Install</a>
</p>

Sideporch is a chat for a team, a club or a family that you run yourself. It works the way people know from Slack: channels, threads, reactions and search. It is free, and every message stays on your server.

Running it is a small job. Sideporch is one program that keeps everything in one folder, with no database or mail server to set up. The smallest VPS or a Raspberry Pi is enough for a thousand people online at once.

## Try it

Open the [live demo](https://sideporch-demo.fly.dev), a real server that starts fresh every night. You can also [reply and vote in a sample chat](https://sideporch.app/#try) without signing up.

To run it on your own computer:

```sh
docker run -p 8080:8080 -v sideporch:/data ghcr.io/niklas-heer/sideporch
```

Then open <http://localhost:8080>. The first person to open it creates the admin account, and invites everyone else with a link. Nobody needs an email address.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="website/static/img/0.8.0/channel-dark.webp">
  <img src="website/static/img/0.8.0/channel.webp" alt="A Sideporch channel with a thread open on the right: messages with reactions, a checklist, and a ranked poll showing which restaurant leads after three rounds.">
</picture>

## Install

On a server, the install script checks the download against the release's checksums and puts one file in place:

```sh
curl -fsSL https://raw.githubusercontent.com/niklas-heer/sideporch/main/install.sh | sh
```

[Run it on a server](https://sideporch.app/docs/get-started/run-on-a-server/) covers starting it at boot and HTTPS. The [install guide](https://sideporch.app/docs/get-started/install/) has Docker Compose, Homebrew, Nix, and packages for Arch Linux and Omarchy.

## Features

| Feature | What you get |
| --- | --- |
| **[Chat](https://sideporch.app/docs/using/chatting/)** | Public and private channels, threads, direct messages, quotes, reactions, files, videos and Markdown |
| **[Polls](https://sideporch.app/docs/using/polls/)** | Pick one, pick several, or rank the options to find what most can live with |
| **[Search](https://sideporch.app/docs/using/search/)** | Filters by person, channel, date and file, and corrects typos |
| **[Phones](https://sideporch.app/docs/using/phones/)** | Installs like an app, with notifications from your own server |
| **[Speech](https://sideporch.app/docs/using/read-aloud-and-dictation/)** | Reads messages aloud and takes dictation, with models that run on your server |
| **[Slack import](https://sideporch.app/docs/community/connect/move-from-slack/)** | Brings your channels, threads and reactions along |
| **[Webhooks](https://sideporch.app/docs/integrations/incoming-webhooks/)** | Tools that post to Slack, such as Gatus and Grafana, work unchanged |
| **[Automations](https://sideporch.app/docs/integrations/automations/)** | Written in Lua or Morrow, a typed language, and tested in the browser |
| **[Public communities](https://sideporch.app/docs/community/people/sign-up-and-trust/)** | Open sign-up, trust levels, roles and [moderation](https://sideporch.app/docs/community/people/moderation/) |
| **[Sign-in](https://sideporch.app/docs/community/people/sign-in-security/)** | Passkeys, authenticator apps, email links and OpenID Connect |
| **[Other servers](https://sideporch.app/docs/community/connect/other-servers/)** | Share channels with another Sideporch server, like Slack Connect |
| **[Updates](https://sideporch.app/docs/get-started/update/) and [backups](https://sideporch.app/docs/community/server/backups/)** | Signed updates from the browser, and a backup in one file, by hand or on a schedule |

## Status

Sideporch is young. It works end to end, but expect rough edges, and breaking changes before 1.0. Keep backups, and read the [release notes](https://github.com/niklas-heer/sideporch/releases) before updating.

It has no voice or video calls, and messages are not end-to-end encrypted: whoever runs the server can read them. It runs on one server, which [load tests](https://sideporch.app/docs/community/server/server-size/) show is plenty for a few thousand people. [What Sideporch is, and isn't](https://sideporch.app/docs/get-started/what-is-sideporch/) has the details.

<a name="a-tour"></a><a name="run-it"></a><a name="update"></a><a name="back-up-and-move"></a><a name="move-from-slack"></a><a name="connect-gatus-and-other-tools"></a><a name="automations"></a><a name="let-ai-write-automations"></a><a name="how-big-a-server"></a><a name="good-to-know"></a>

## Documentation

Everything else is at **[sideporch.app/docs](https://sideporch.app/docs/)**. Useful starting points are [running a server](https://sideporch.app/docs/get-started/run-on-a-server/), [moving from Slack](https://sideporch.app/docs/community/connect/move-from-slack/), [automation examples](https://sideporch.app/docs/integrations/automations/examples/), [letting AI write automations](https://sideporch.app/docs/integrations/automations/ai-and-mcp/) and [how it works under the hood](https://sideporch.app/docs/under-the-hood/).

## Develop

Tool versions and tasks live in `mise.toml`:

```sh
mise run dev           # run locally with data in ./data
mise run check         # formatting, Clippy, unit and end-to-end tests
mise run ci            # the Linux CI pipeline in containers, through Dagger
mise run build-static  # static Linux binaries with zig and musl
mise run image         # build the container image and load it into Docker
mise run site          # preview the website and docs at http://127.0.0.1:1111
```

The web interface is rendered on the server with [maud](https://maud.lambda.xyz) and styled with [encre-css](https://gitlab.com/encre-org/encre-css), a Rust implementation of Tailwind, so there is no Node toolchain. [AGENTS.md](AGENTS.md) explains the code, [website/README.md](website/README.md) the website and its screenshots, and [decisions/](decisions/) why things are the way they are.

## License

[MIT](LICENSE). Diagrams are drawn by the embedded [Mermaid](https://mermaid.js.org) (MIT; see `assets/vendor/README.md`). Icons are from [Phosphor](https://phosphoricons.com) (MIT). The embedded [Atkinson Hyperlegible Next](https://github.com/googlefonts/atkinson-hyperlegible-next) font is under the [SIL Open Font License](assets/fonts/OFL.txt).
