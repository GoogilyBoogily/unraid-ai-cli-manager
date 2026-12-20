# Skillshare on Unraid

Skillshare starts disabled. Each server reads its own mounted source. Each host can mount a private mirror of the same source. Anyone who can edit this copy can influence an agent running as root. Keep credentials and private desktop settings out of it.

## Prepare the source

Use a directory such as `/mnt/user/appdata/team-skills`. Keep the directory and imported files root-owned and remove group and other write permission. Use a unique stable identity in the plain text file `source-id`, for example `team-skills-01`. Change the identity if you replace the source. This label identifies the copy and provides no publisher signature. The manager checks both location and identity. Changing either requires **Trust and enable** again.

```text
team-skills/
  source-id
  skills/
    example/
      SKILL.md
      references/
        guide.md
  extras/
    claude/instructions.md
    codex/instructions.md
```

Use standard Skillshare skill folders with valid SKILL.md front matter. Source skills are optional when importing instructions. Supply at least one eligible file. Use ASCII names of up to 96 characters starting with a letter or digit, followed by letters, digits, dots, underscores or hyphens. Use UTF-8 regular files, no links. The limits are 256 files, 256 KiB per file, 2 MiB total, 512 entries and seven directory levels below skills. Files are copied without execute permissions.

The plugin reads a mounted mirror. Maintain that mirror separately if you use Git. The plugin never pushes, runs source setup scripts, or loads a supplied Skillshare configuration. It runs the pinned CLI with a disposable home and a generated copy-mode configuration. Only verified copies of the selected text files reach the live agent.

| Agent | Skills under /root | Optional instructions under /root |
| --- | --- | --- |
| Claude Code | .claude/skills | .claude/CLAUDE.md |
| Codex | .codex/skills | .codex/AGENTS.md |
| OpenCode | .opencode-managed/config/opencode/skills | None |
| Pi | .pi/agent/skills | None |

Instructions use whole-file ownership. Existing files require a decision even when their contents match. Omit the instructions file to leave existing instructions alone on initial setup. No hooks, extensions, MCP servers or project settings are imported.

## Machine overrides for Claude Code and Codex

Leave **Machine folder** blank to use only the shared files. To customize one server, enter a single directory name like `baddong` on that server. The manager reads `machines/baddong/` inside the trusted source. It never guesses from the hostname.

```text
team-skills/
  source-id
  skills/example/SKILL.md
  skills/common/SKILL.md
  extras/claude/instructions.md
  machines/baddong/
    skills/example/SKILL.md
    extras/codex/instructions.md
```

Both agents on this server receive the machine's version of `example` and the shared `common` skill. A matching skill replaces the entire shared folder, including references and helpers. Each agent's machine instructions replace its shared instructions as a whole file. Claude uses the shared instructions in this example.

The selected directory must exist. If it's unavailable, sync stops and keeps the applied files. Removing an override inside an existing directory exposes the shared version again. Use **Review every change** to inspect replacements before they apply. Changes that remove managed files always require review. The same file and directory limits apply across both folders.

This option uses the mounted mirror only. Desktop rendering and sync stay separate. Before downgrading to a version without machine support, disable sync for agents with a machine folder and verify the settings no longer contain that selection. Older versions reject the new field.

## Enable and review

1. Initialize the target agent. Choose **Install shared CLI** under **Settings → AI Agent Manager → Skillshare**. The confirmation names the agent whose storage and RAM reserves apply. This installs the shared [0.38.6 Linux x86-64 release](https://github.com/runkids/skillshare/releases/tag/v0.38.6). Both archive and executable must match the SHA-256 digests pinned in the plugin. A later plugin can change the approved version. Use the same button to install its pin.
2. Open **Connect source** and enter the mounted path and identity. **Reuse a saved source** copies the path and identity, plus the machine folder for supported agents. Each agent keeps its own review and sync settings. Choose **Review every change** for strict approval or **Manual sync only** to skip automatic checks. **Trust and enable** records the source and requests the first sync.
3. The monitor checks after agent restore and hourly by default. **Sync now** requests an immediate check. Inspect the listed files in your source before approving. Review IDs bind the CLI version, agent, source settings, proposed content, live files and ownership record. Changed inputs require a new review. Removing managed files requires approval.
4. Start a new agent session to pick up changes. No running session is restarted.

Local conflicts block the entire batch. **Adopt local edits** takes the current files as baseline and pauses automatic application. **Reapply source** replaces the reviewed files and retains the prior contents for rollback. **Keep conflicts local** relinquishes those paths, excluding them from future sync and rollback. These choices apply to all listed conflicts in that agent. **Roll back** restores the preceding managed files and pauses automatic changes. Approving a later revision resumes automatic application unless strict review is enabled. Under **Manage sync**, **Disable** stops sync and leaves local files and the cache intact.

## Recovery and diagnostics

The manager saves applied files through the agent's normal generations. They restore without the source or internet. Skillshare's executable cache, previous contents and interrupted change records live under `/mnt/user/appdata/ai-cli-manager-skillshare`. Each file is published separately. An interruption can leave a mixed set until the next sync reconciles the journal. Keep conflicting copies for review. Empty directories may remain when managed files are retired.

Check `ai-cli-manager status --tool all --json` under each agent's `skillshare` and `settings.skillshare` fields. The asynchronous CLI accepts the same request as the Settings page on stdin.

```sh
printf '%s\n' '{"action":"sync","tool":"claude","confirm":true}' | ai-cli-manager skillshare
```

For an unavailable source, restore its mount and verify the identity before retrying. For a failed cache check, reinstall the pinned binary. For a local conflict, compare both files before deciding. Disable Skillshare for every configured agent before downgrading to 0.6.0 so the older settings reader can load the configuration.
