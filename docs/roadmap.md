# AI Agent Manager roadmap

## Current priorities

1. Verify agent persistence and Herdr recovery before expanding configuration management. BadDong runs the 0.9.5 pilot with automatic recovery off. The [native resume trial](server-validation.md#baddong-093-conversation-pilot) covered manual recovery from RAM. Manager-controlled recovery on Unraid, a cold boot and array cycling remain open. Array events and reboots require separate approval.
2. Keep 0.10.0 focused on shared skills and instructions for Claude Code and Codex. Reuse upstream Skillshare and the existing [mounted source and review workflow](skillshare.md). Support per-machine overrides, preserve local edits and verify offline restore. Keep desktop sync working as it does today.
3. Defer publishing pipelines, proposal repositories, custom signing, advanced profile composition, cross-machine dashboards and management of MCP servers, hooks and plugins until a concrete use case warrants them.

The milestones below record the original plan. See [desktop validation](desktop-validation.md), [server validation](server-validation.md) and [distribution](distribution.md) for evidence and release gates.

## Release process for every milestone

Proceed autonomously between independently deployable milestones. Stop for explicit approval gates or concrete blockers. Get independent Claude Opus review before execution and acceptance. Complete implementation before changing automated tests. Run regression, failure, upgrade and packaging checks. Update documentation, commit, push and verify CI. Record the commit, checksums, environment, results and outstanding gates here or in the linked validation record.

Use GitHub Actions builds for deployments. Starting with milestone 9, use the Development draft assets created by Actions. Repository collaborators with write access can read the draft. Verify the archive against the manifest. Local builds remain useful for development. The locally built 0.1.5 pilot predates this policy. Run applicable non-disruptive checks on BadDong. Keep disruptive tests pending until an explicitly approved maintenance window. Desktop fixtures cannot satisfy those gates.

## 1. Rust adapters and rebranding

Change the Settings entry, dashboard and future listing to **AI Agent Manager**. Preserve repository, executable, plugin ID, manifest URL, storage paths, settings, schedules and integrations.

Separate shared installation and persistence from optional update, authentication, hook, discovery, recovery, launch, service and readiness capabilities. Ship built-in Rust adapters. Keep vendor-specific validation in each adapter. Distinguish unavailable, disabled, unverified and manually configured features.

**Exit check.** Exercise both existing agents and a representative limited adapter. Verify an upgrade preserves CLI behavior, status consumers, settings, state and schedules.

## 2. Upstream updates, rollback and storage

Replace mandatory catalog approval with official vendor releases. Require a one-time per-agent policy review for existing installations. Preserve versions, monitoring and saves while pending. Fresh installs default to automatic stable updates. Expose latest non-prerelease, explicit preview and exact pins where supported. Show operational readiness separately from tested compatibility.

Prefer direct artifacts, verify vendor checksums and signatures where available and use official installers only when necessary. Validate staged layouts and helpers. Keep boot recovery offline. Never automatically downgrade or interrupt work. Allow safe side-by-side activation, waiting for idle or waiting for closure where supported. Defer Codex switching with affected processes until proven safe. Stage daemon and Core updates for natural restarts. Show running, installed and staged versions.

Roll back failed activation automatically. Offer manual rollback for runtime regressions. Skip a failed release until explicit retry or a newer release. Retain two previous releases and protect running packages. Keep a pre-update recovery point per pending update until acceptance. Require explicit approval before reverting user state, including incompatible databases.

Default to two completed generations, 5 GiB persistent reserve and the greater of 1 GiB or 5% free RAM. Prioritize saves over downloads. Show physical, logical and reclaimable space by component. Prune only obsolete manager artifacts. Never expire conversation history.

**Exit check.** Exercise migration with automatic updates enabled, offline boot fixtures, rejected downloads, active sessions, storage exhaustion and failed saves after activation. Test Codex helper and daemon compatibility here. Keep activation deferred while affected processes run unless those tests establish safe switching.

## 3. Optional Herdr Core

Integrate Core in the plugin, disabled by default. Consume the same public readiness and session interfaces available to external tools. Use RAM-first persistence under `/mnt/user/appdata/herdr-core`. Inventory safe durable files before restoring identity, configuration and workspace organization. Exclude locks, sockets, stale processes and launch requests.

Provide SSH setup guidance, existing Tailscale discovery and diagnostics. Keep sockets local. Leave host access controls, ports, keys and client configuration alone. Support confirmed restart and recovery only once recovery is available.

**Exit check.** Verify readiness gating, offline restore, idempotent start and bounded shutdown in isolation. Keep production activation behind lifecycle validation. Preserve the [Herdr experiments](herdr-integration.md) as evidence of their tested scope.

## 4. Session tracking and recovery

Track interactive agents across Herdr, SSH, Unraid terminals and multiplexers. Exclude automation and sign-in flows. Combine hooks, process identity and terminal events. Distinguish intentional close, disconnect and interruption. Dismiss without deleting history. Send conflicting evidence to manual review.

Keep a RAM registry and journal lifecycle changes immediately under private appdata. Consolidate periodically. Record only needed identifiers, validated preferences, terminal mapping, cwd, intent and claims. Never journal prompts, credentials, arbitrary commands or environment dumps. Reconcile with committed conversation data and live processes before claiming a launch.

Recover eligible conversations independently inside Herdr when ready. Require per-agent consent for automatic recovery with two concurrent launches spaced three seconds apart. Resume the exact ID in its original directory at an idle prompt. Never replay tasks. Preserve names and organization where supported and group new recoveries by project. Use existing titles without inference calls.

Allow any accessible directory. Verify mounts and project identity where possible. Never create missing paths. Retry unavailable projects indefinitely with backoff capped at five minutes. Require confirmation for remaps. Preserve supported model and reasoning preferences within administrator policy. Require explicit authorization for elevated permissions.

For confirmed crashes, retry after 10, 30 and 90 seconds. Reset after 15 healthy minutes. Require review for ambiguity, failed authentication or exhausted retries. At shutdown close admission and capture intent before stopping owned agents and Core. Leave independent processes alone and report storage blockers. Share 120 seconds across capture (5), agent drain (30), Core stop (10), final saves (65) and margin (10). Carry unused time forward. Enforce phase deadlines, preserve the final save window and report any drain timeout.

**Exit check.** Test duplicate prevention, missed events, stale claims, intentional closure, missing projects, independent sessions, partial saves and exact idle recovery. Verify real cold boot and array cycling only during approved maintenance.

## 5. OpenCode and Pi Coding Agent

Include both alongside Claude Code and Codex in the initial public release. Implement every natively supported capability, including extension preservation, provider settings and exact recovery. Verify upstream interfaces before choosing paths or launch flags.

**Exit check.** Publish a capability matrix backed by adapter tests and disposable real sessions. Report unsupported behavior explicitly.

## 6. Providers, authentication and credential protection

Manage providers centrally with explicit assignments, agent overrides, default models, local inference, custom endpoints, connection tests and model discovery where supported. Agents own retries, routing and fallback. Never implicitly share subscription credentials or switch billing methods.

Support subscription and metered API access through official web or device flows where available, with terminal fallback. Make API key entry write-only. Keep secrets out of logs, persistent browser storage, flash and diagnostics. Exclude authentication terminals from recovery.

Use native root-only credential storage with optional encryption off by default. Keep keys separate. Save sign-in immediately and expedite refresh saves. Prevent old generations and rollbacks from reviving superseded or signed-out credentials.

**Exit check.** Test replacement, logout, unavailable keys, offline restart, rollback, CSRF rejection, secret redaction and provider isolation.

## 7. Optional Skillshare and configuration ownership

Keep Skillshare disabled by default. Support installation, updates, persistence, status and manual sync. Require explicit source trust and renewed approval on identity or location changes. Default to asynchronous startup pulls and hourly checks after setup. Never publish automatically. Restore the last good configuration offline. Offer stricter review and rollback.

Modify only owned settings. Preserve user instructions, skills, extensions, MCP servers, other hooks, project settings and formatting where supported. Preserve conflicts and offer adoption, reapplication or relinquishing ownership.

**Exit check.** Verify offline startup, changed sources, local edits, symlinks and failed synchronization without overwriting user changes.

## 8. Dashboard, notifications and diagnostics

Consolidate the controls shipped in earlier milestones into native light and dark views under Overview, Agents, Sessions, Herdr, Providers, Storage, Settings and Diagnostics.

Support session creation, details, rename, organization, resume, retry, remap, dismiss and confirmed stop of owned sessions. Validate paths, executable choices and typed arguments. Keep terminal interaction in Herdr. Use native Unraid alerts with configurable severity, cooldowns, deduplication, recovery summaries, resolution notices, test alerts and private event history.

**Exit check.** Verify authenticated actions, error handling, accessible status displays, no shell interpolation, no secret leakage and quiet routine successes.

## 9. Distribution and production acceptance

Pin build inputs, normalize permissions and archive metadata, and publish checksums and provenance. Use private Development artifacts, a dedicated Beta manifest and Stable through Community Applications. Promote the tested package without recompiling. Pilot Beta on BadDong before Stable on DongDaDong.

**Exit check.** Complete the [server gates](server-validation.md), including approved cold boot, array cycles, migration, rollback, uninstall and reinstall. Verify desktop and iPhone reconnection. Validate and scan the listing before submission. Record outstanding failures without marking them passed.
