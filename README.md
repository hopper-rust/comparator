# Comparator

Comparator is the Discord bot of [Hopper](https://github.com/hopper-rust/hopper), which ports Fabric and NeoForge mods to Horizon and Sunrise. Not an official Horizon or Sunrise project. It is named after the Minecraft block that reads what is in a hopper.

| Command | Answer |
|---|---|
| `/check <mod>` | Can this mod be ported? Takes a Modrinth link or name. |
| `/library <name>` | What a Minecraft or mod loader name becomes in Horizon and Sunrise. |
| `/ports` | The finished ports. |

It also posts merged pull requests in one channel, without notifying anyone.

The answers come from [usehopper.dev](https://usehopper.dev). The bot never reads messages, and it uses no AI.

## Run it

Set these environment variables, then `cargo run`:

| Variable | |
|---|---|
| `DISCORD_TOKEN` | The bot's token. Keep it secret. |
| `FEED_CHANNEL` | The id of the channel for merged pull requests. Without it, they aren't posted. |
| `FEED_REPOS` | The repositories to watch, separated by commas. Hopper's own by default. |
| `HOPPER_SITE` | `https://usehopper.dev` by default. |

To try it without Discord or a token:

```sh
cargo run -- --ask check sodium
cargo run -- --preview 2026-12-01T00:00:00Z
```

[deploy](deploy) has what a Raspberry Pi needs to run it.

## License

[MIT](LICENSE)
