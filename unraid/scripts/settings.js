(() => {
  'use strict';
  const root = document.getElementById('ai-cli-manager');
  const message = document.getElementById('manager-message');
  const interval = document.getElementById('backup-interval');
  const csrf = root.dataset.csrf;
  const diagnostics = root.querySelector('#manager-diagnostics');
  const options = [...diagnostics.querySelectorAll('input, select')];
  const retention = root.querySelector('#retention-days');
  let retentionEdited = false;
  let intervalEdited = false;
  interval.addEventListener('change', () => { intervalEdited = true; });
  retention.addEventListener('input', () => { retentionEdited = true; });
  let pending = null;
  let submitting = 0;
  let dirty = false;
  diagnostics.addEventListener('input', () => { dirty = true; });
  async function request(body) {
    const response = await fetch('/plugins/ai-cli-manager/include/actions.php', {
      method: 'POST', credentials: 'same-origin',
      headers: {'Content-Type': 'application/json', 'X-CSRF-Token': csrf},
      body: JSON.stringify({...body, csrf_token: csrf})
    });
    if (!response.headers.get('content-type')?.includes('application/json')) {
      throw new Error('Unexpected server response. Check your Unraid sign-in and reload the page.');
    }
    const result = await response.json();
    if (!response.ok) throw new Error(result.error || 'Manager request failed');
    return result;
  }
  function field(list, label, value) {
    const term = document.createElement('dt');
    const description = document.createElement('dd');
    term.textContent = label;
    description.textContent = value;
    list.append(term, description);
  }
  function date(value) { return value ? new Date(value * 1000).toLocaleString() : 'Never'; }
  function showUsage(section, report, busy) {
    const panel = section.querySelector('[data-usage]');
    if (!report) {
      panel.querySelectorAll('button').forEach(button => button.remove());
      if (panel.firstChild) panel.firstChild.textContent = 'Previous measurement. Measure again before cleanup.';
      return;
    }
    panel.replaceChildren();
    const totals = document.createElement('dl');
    field(totals, 'Stored bytes', report.stored_bytes.toLocaleString());
    field(totals, 'Bytes saved by hardlinks', report.shared_bytes.toLocaleString());
    for (const [component, usage] of Object.entries(report.components || {})) {
      field(totals, component + ' (bytes)', 'Physical ' + usage.physical_bytes.toLocaleString() +
        ' · Logical ' + usage.logical_bytes.toLocaleString() + ' · Reclaimable ' + usage.reclaimable_bytes.toLocaleString());
    }
    const caption = document.createElement('p');
    caption.textContent = 'Latest measurement';
    panel.append(caption, totals);
    function offer(kind, identifier, label) {
      if (!identifier) return;
      const button = document.createElement('button');
      button.type = 'button';
      button.disabled = busy;
      Object.assign(button.dataset, {action: 'cleanup', kind, identifier});
      button.textContent = 'Delete ' + label + ' (' + identifier + ')';
      panel.append(button);
    }
    offer('previous', report.previous, 'previous recovery point');
    offer('legacy', report.legacy, 'legacy migration backup');
    report.packages.forEach(identifier => offer('package', identifier, 'unused package'));
  }
  function indicator(section, selector, label, tone) {
    const badge = section.querySelector(selector);
    badge.hidden = !label;
    badge.textContent = label;
    badge.dataset.tone = tone;
  }
  function signIn(tool) {
    return {
      unverified: 'Credentials saved · sign-in unverified',
      file_present: 'Credentials saved · sign-in unverified',
      missing_or_external: 'No local credentials. Check terminal sign-in.',
      refresh_required: 'Refresh needed. Check sign-in in a terminal.',
      expired: 'Credentials expired. Sign in again.',
      invalid: 'Invalid credentials file. Check terminal sign-in.',
      unsupported: 'Sign-in check unavailable'
    }[tool.authentication_evidence || tool.authentication] || 'Unable to check credentials';
  }
  function overview(section, tool) {
    const unavailable = tool.status_unavailable;
    const setup = unavailable || !tool.settings.initialized;
    const repair = tool.hook_health === 'Missing' || tool.errors.some(error =>
      ['migration_recovery_required', 'native_update_policy_changed'].includes(error.code));
    section.querySelector('[data-setup]').hidden = !!tool.linked_home || (!setup && !repair);
    section.querySelector('[data-primary]').hidden = setup;
    section.querySelector('[data-maintenance]').hidden = setup;
    section.querySelector('.aim-metrics').hidden = setup && !tool.versions?.installed;
    section.querySelector('[data-location]').textContent = unavailable ? 'Storage unavailable' : tool.storage_path;
    section.querySelector('[data-action="initialize"]').hidden = !setup && !repair;
    section.querySelector('[data-adoption]').hidden = !setup && !repair;
    const settings = tool.settings;
    const toggle = value => value ? 'On' : 'Off';
    section.querySelector('[data-encryption-summary]').textContent = unavailable ? 'Unknown' : toggle(settings.encrypt_credentials);
    section.querySelector('[data-updates-summary]').textContent = unavailable ? 'Unknown' :
      !settings.upstream_enabled ? 'Paused' : settings.automatic_updates ? 'Automatic' : 'Manual';
    const consent = section.querySelector('[data-host-consent]');
    if (consent) {
      consent.closest('label').hidden = !setup || !!tool.linked_home;
      if (!setup) consent.checked = false;
    }
    section.querySelector('[data-installed]').textContent = unavailable ? '—' : tool.versions.installed || 'Missing';
    section.querySelector('[data-saved]').textContent = unavailable ? '—' : date(tool.last_successful_backup);
    const readiness = unavailable ? 'Status unavailable' : setup ? 'Not set up' :
      tool.readiness === 'ready' ? 'State ready' : tool.readiness.replaceAll('_', ' ');
    const tone = {ready: 'good', needs_attention: 'bad', disabled: 'neutral'}[tool.readiness] || 'warn';
    indicator(section, '[data-readiness]', readiness.charAt(0).toUpperCase() + readiness.slice(1) +
      (tool.operation === 'busy' ? ' · Busy' : ''), unavailable ? 'bad' : tone);
    const monitor = tool.monitor;
    const state = monitor?.error ? 'Error' : !monitor?.watching ? 'Inactive' : monitor.pending ? 'Save pending' : 'Watching';
    indicator(section, '[data-monitor]', unavailable || !tool.settings.enabled ? '' : 'Monitor · ' + state,
      monitor?.error ? 'bad' : !monitor?.watching || monitor.pending ? 'warn' : 'good');
    indicator(section, '[data-restart]', unavailable || tool.readiness === 'restart_required' ? '' :
      tool.restart_required ? 'Restart required' : '', 'warn');
  }
  function refresh() {
    if (submitting) return;
    pending ??= loadStatus().finally(() => { pending = null; });
    return pending;
  }
  async function finishSubmission(control) {
    await pending;
    submitting--;
    if (!control.dataset.action && !control.dataset.herdr && control.dataset.setting !== 'allow_root_recovery') control.disabled = false;
    await refresh();
  }
  async function loadStatus() {
    try {
      const status = await request({action: 'status', tool: 'all'});
      if (submitting) return;
      renderSkillshare(status.tools);
      const initialized = Object.values(status.tools).filter(tool =>
        tool.settings?.initialized && tool.capabilities?.session_discovery !== false);
      root.querySelector('[data-session-summary]').textContent = initialized.length
        ? 'Session history · ' + initialized.length + (initialized.length === 1 ? ' agent' : ' agents')
        : Object.values(status.tools).some(tool => tool.status_unavailable)
          ? 'Status unavailable · Check Overview' : 'Set up an agent in Overview to start tracking sessions.';
      const core = status.herdr;
      const agents = Object.values(status.tools);
      const enabled = agents.filter(tool => tool.settings?.enabled);
      const unknown = agents.some(tool => tool.status_unavailable);
      const coreReady = !!(core?.enabled && core.ready && !core.busy);
      const recovering = enabled.filter(tool => tool.settings.allow_root_recovery);
      const waiting = Object.entries(status.tools).filter(([,tool]) => tool.settings?.enabled && !tool.accepting_sessions)
        .map(([name,tool]) => name + (['expired','invalid','missing_or_external'].includes(tool.authentication_evidence)
          ? ' (check terminal sign-in)' : tool.restart_required ? ' (restart required)' : ' (check Overview)'));
      root.querySelector('[data-agent-count]').textContent = unknown ? 'Agent status incomplete' :
        enabled.length ? enabled.filter(tool => tool.readiness === 'ready').length + ' of ' + enabled.length + ' enabled agents · State ready' : 'No agents enabled';
      root.querySelector('[data-recovery-summary]').textContent = unknown ? 'Recovery status incomplete' :
        'Auto recovery · ' + (!core?.enabled ? 'Off' : !coreReady && recovering.length ? 'Waiting for Herdr' : recovering.length ? recovering.length + ' opted in' : 'Off');
      root.querySelector('[data-core-summary]').textContent = 'Herdr · Unknown';
      if (core) {
        const state = core.busy ? 'Working' : core.ready ? 'Ready' : core.enabled ? 'Waiting' : 'Disabled';
        root.querySelector('[data-core-summary]').textContent = 'Herdr · ' + (core.error ? 'Needs attention' : state);
        root.querySelector('[data-core-status]').textContent =
          `Core ${core.version} · ${state} · Tailscale interface ${core.tailscale_interface ? 'detected' : 'not detected'}` +
          (!coreReady && waiting.length ? ' · Waiting for ' + waiting.join(', ') : '') +
          (core.error && core.error !== 'waiting_for_agents' ? ` · ${core.error}` : '');
        root.querySelectorAll('[data-herdr]').forEach(button => {
          button.disabled = core.busy || (button.dataset.herdr === 'disable' ? !core.enabled : core.ready || waiting.length > 0);
        });
      }
      if (!retentionEdited) retention.value = status.closed_session_days;
      if (!dirty) {
        for (const input of options) {
          input[input.type === 'checkbox' ? 'checked' : 'value'] = status.diagnostics[input.name];
        }
        diagnostics.disabled = false;
      }
      const profile = root.querySelector('[data-profile]');
      if (document.activeElement !== profile) profile.value = status.save_profile;
      if (!intervalEdited && document.activeElement !== interval) interval.value = status.backup_interval_minutes;
      root.querySelectorAll('fieldset[data-tool]').forEach(section => {
        const tool = status.tools[section.dataset.tool];
        const list = section.querySelector('[data-status]');
        const notices = section.querySelector('[data-notices]');
        notices.replaceChildren();
        list.replaceChildren();
        overview(section, tool);
        const actions = section.querySelector('[data-releases]');
        actions.replaceChildren();
        const events = section.querySelector('[data-events]');
        events.replaceChildren();
        const panel = section.querySelector('[data-sessions]');
        panel.toggleAttribute('data-unavailable', !tool.settings?.initialized || tool.capabilities?.session_discovery === false);
        displaySessions(panel);
        const needsConsent = ['pi', 'opencode'].includes(section.dataset.tool) && tool.root_recovery_consent_required;
        const blocker = tool.status_unavailable ? 'Agent status unavailable.' :
          !tool.settings.initialized ? 'Set up this agent in Overview.' :
          tool.session_warning || tool.session_recovered ? 'Review the session index warning in Overview.' :
          !coreReady ? 'Start Herdr Core under Herdr to manage sessions.' :
          !tool.accepting_sessions ? 'Check agent readiness in Overview. ' + signIn(tool) :
          needsConsent ? 'Review the Herdr recovery permission under Agents.' : '';
        panel.toggleAttribute('data-no-core', !coreReady);
        panel.toggleAttribute('data-no-launch', !!blocker);
        panel.querySelectorAll('[data-session-control]').forEach(button => {
          button.disabled = !coreReady || (button.dataset.sessionControl === 'launch' && !!blocker);
        });
        panel.querySelector('[data-new]').hidden = !coreReady;
        panel.querySelector('[data-session-help]').textContent = blocker || signIn(tool);
        if (tool.status_unavailable) {
          section.querySelector('[data-action="restore-version"]').hidden = true;
          field(notices, 'Status unavailable', tool.errors.map(error => error.error).join(' '));
          section.querySelectorAll('input, select, button').forEach(control => {
            control.disabled = control.dataset.action !== 'initialize' && !control.hasAttribute('data-host-consent');
          });
          section.querySelector('[data-usage]').replaceChildren();
          section.querySelector('[data-rows]').replaceChildren();
          return;
        }
        panel.querySelectorAll('input, select').forEach(input => { input.disabled = false; });
        panel.querySelector('[data-create]').disabled = !!blocker || panel.hasAttribute('aria-busy');
        section.querySelector('[data-page]').disabled = !tool.settings.initialized;
        section.querySelectorAll('[data-destination], [data-choice]').forEach(control => { control.disabled = false; });
        for (const item of tool.events) {
          const row = document.createElement('li');
          row.textContent = [date(item.time), item.operation, item.state, item.code, item.diagnostic_error].filter(Boolean).join(' · ');
          events.append(row);
        }
        const busy = tool.operation === 'busy';
        const override = section.querySelector('[data-profile]');
        override.disabled = busy;
        if (document.activeElement !== override) override.value = tool.settings.save_profile || 'inherit';
        const recoveryHelp = section.querySelector('[data-recovery-help]');
        const optedIn = !!tool.settings.allow_root_recovery;
        const reason = !coreReady ? 'Start Herdr Core under Herdr first.' :
          !tool.settings.initialized || !tool.settings.enabled ? 'Initialize and enable this agent first.' : '';
        recoveryHelp.hidden = !reason;
        recoveryHelp.textContent = reason + (optedIn ? ' You can revoke the saved permission now.' : '');
        section.querySelector('[data-auto-summary]').textContent =
          optedIn ? (reason ? 'Inactive' : 'On') : (reason ? 'Unavailable' : 'Off');
        section.querySelectorAll('[data-setting]').forEach(input => {
          input.checked = tool.settings[input.dataset.setting];
          input.disabled = busy || (input.dataset.setting === 'allow_root_recovery' && !!reason && !optedIn) ||
            (input.dataset.setting === 'enabled' && !tool.settings.initialized);
        });
        section.querySelectorAll('[data-action]').forEach(button => {
          button.disabled = busy || (button.dataset.action === 'initialize' ? !!tool.linked_home : !tool.settings.initialized);
        });
        section.querySelectorAll('[data-reserve]').forEach(input => {
          input.disabled = busy;
          if (document.activeElement !== input) input.value = tool.settings[input.dataset.reserve];
        });
        if (tool.upstream_review_required) field(notices, 'Updates paused', 'Review the channel and automatic updates in Agents, then allow vendor downloads. State saves continue.');
        if (tool.updates?.failed) field(notices, 'Skipped release', tool.updates.failed + ' · Update Now retries this version if still selected.');
        function versionButton(action, version, label) {
          const button = document.createElement('button');
          button.type = 'button';
          button.disabled = busy || !tool.settings.initialized;
          button.textContent = label + ' ' + version;
          Object.assign(button.dataset, {action, version});
          actions.append(button);
        }
        if (tool.updates?.pending.length && tool.updates.pending.at(-1) !== tool.versions.cached) {
          field(notices, 'Update recovery', 'The last requested version differs from the saved release. Check the installed version and save state before accepting.');
        }
        if (tool.updates?.acceptance_required) field(notices, 'Updates paused', 'Review the saved release under Restore and manage versions.');
        if (tool.updates?.pending.length && tool.versions.installed && tool.versions.installed === tool.versions.cached) {
          versionButton('accept-version', tool.versions.installed, 'Accept');
        }
        for (const version of tool.updates?.previous || []) {
          if (version !== tool.versions.installed) versionButton('rollback', version, 'Roll back to');
        }
        section.querySelector('[data-action="update"]').disabled ||= !tool.settings.upstream_enabled;
        const release = section.querySelector('[data-release]');
        release.disabled = busy;
        if (document.activeElement !== release) {
          const policy = tool.settings.release_policy;
          const pinned = policy.pinned;
          const choices = new Set(tool.approved_versions);
          if (pinned) choices.add(pinned);
          release.querySelectorAll('[data-pin]').forEach(option => option.remove());
          choices.forEach(version => {
            const option = new Option('Pin ' + version, version);
            option.dataset.pin = version;
            release.add(option);
          });
          release.value = pinned || policy;
        }
        const restore = section.querySelector('[data-action="restore-version"]');
        restore.hidden = !tool.settings.upstream_enabled || !tool.version_mismatch;
        restore.dataset.version = tool.configured_version || '';
        showUsage(section, tool.storage_usage, busy);
        field(list, 'State', tool.readiness.replaceAll('_', ' ') + ' / ' + tool.operation);
        if (tool.session_recovered) field(notices, 'Session recovery', 'A damaged index was preserved in RAM. Review it before reboot.');
        if (tool.session_warning) field(notices, 'Session metadata', 'Tracking failed. Check the index and hook input before recovery.');
        field(list, 'Operational', tool.operational ? 'Yes' : 'No');
        const authWarning = !['file_present','unverified','unsupported'].includes(tool.authentication_evidence || tool.authentication);
        field(tool.settings.enabled && authWarning ? notices : list, 'Sign-in', signIn(tool));
        field(list, 'Conversation state', {state_ready: 'Ready for a resume attempt', previous_generation: 'Previous recovery point', unavailable: 'Unavailable'}[tool.conversation_recovery]);
        field(list, 'Session prerequisites', tool.accepting_sessions ? 'Met · project permissions checked at launch' : 'Pending');
        if (tool.release_integrity) field(list, 'Release integrity policy', tool.release_integrity === 'pinned' ? 'Archive SHA-256 pinned' : 'GitHub release digest only');
        field(list, 'Server compatibility', tool.vendor_approved ? 'Pilot tested' : 'Unverified');
        field(list, 'Running CLI', tool.versions.running.join(', ') || 'None');
        if (tool.job?.refusal) field(notices, 'Request declined', tool.job.refusal);
        if (tool.log_error || tool.job?.diagnostic_error) field(notices, 'Notification or log error', tool.log_error || tool.job.diagnostic_error);
        field(list, 'Cached version', tool.versions.cached || 'Missing');
        if (section.dataset.tool === 'codex') field(list, 'Running daemon', tool.versions.daemon.join(', ') || 'Not running');
        field(list, 'Configured version', tool.configured_version || 'Checked at update time');
        if (tool.versions.staged_daemon) field(list, 'Daemon selected for next start', tool.versions.staged_daemon);
        if (tool.version_mismatch) field(notices, 'Version mismatch', 'Installed version differs from the selected release.');
        if (tool.update_deferred) field(notices, 'Automatic update', tool.deferral_reason === 'busy' ? 'Queued behind another job' : 'Waiting for sessions to exit or update checks to pass');
        if (tool.monitor?.error) field(notices, 'Monitor error', tool.monitor.error);
        field(['Missing', 'Unsupported', 'Disabled by policy'].includes(tool.hook_health) ? notices : list, 'Agent hooks', tool.hook_health === 'Managed' ? 'Managed · waiting for first signal' : tool.hook_health);
        field(list, 'Storage', tool.storage_path);
        if (Number.isFinite(tool.storage_available_bytes)) field(list, 'Available space', (tool.storage_available_bytes / 1073741824).toFixed(2) + ' GiB');
        if (tool.persistence_method) field(list, 'Last save method', tool.persistence_method === 'hardlink' ? 'Incremental with hardlinks' : 'Independent copy');
        if (tool.last_backup_package_error) field(notices, 'Package warning', 'The last save used a cached package. Check the live installation.');
        if (tool.recovery_warning) field(notices, 'Recovery warning', 'Restored a previous generation. Check recent conversations and sign in again if needed.');
        if (tool.cleanup_warning) field(notices, 'Cleanup incomplete', 'State was saved. Check storage permissions and retained generations. Cleanup retries after the next save.');
        field(list, 'Last successful update', date(tool.last_successful_update));
        field(tool.restart_required ? notices : list, 'Restart required', tool.restart_required ? 'Finish active work before restarting (' + Object.keys(tool.restart_reasons).filter(key => tool.restart_reasons[key]).join(', ') + ')' : 'No');
        field(list, 'Native update policy', !tool.native_update_policy.configured ? 'Check configuration' :
          tool.native_update_policy.verified_on_server ? 'Verified on server' : 'Configured · verification pending');
        if (tool.errors.length) field(notices, 'Needs attention', tool.errors.map(error => `${error.code}: ${error.error}`).join('\n'));
        if (tool.job) field(list, 'Last job', `${tool.job.job_identifier}: ${tool.job.state}`);
      });
      root.querySelector('[data-refresh-error]').textContent = '';
    } catch (error) {
      root.querySelectorAll('[data-setting="allow_root_recovery"], [data-create], [data-session-control], [data-herdr]').forEach(button => { button.disabled = true; });
      root.querySelector('[data-refresh-error]').textContent = 'Status refresh failed. Displayed values may be stale. ' + error.message;
    }
  }
  root.addEventListener('change', async event => {
    const input = event.target.closest('[data-setting], [data-profile], [data-release], [data-reserve]');
    if (!input) return;
    input.disabled = true;
    submitting++;
    try {
      if (input.dataset.setting === 'allow_root_recovery' && input.checked &&
          !window.confirm('Allow automatic recovery as root, including pending sessions? Review project trust, providers and extensions first. Pi has no built-in shell approval gate.')) return;
      if (input.dataset.setting === 'encrypt_credentials' &&
          !window.confirm(input.checked ? 'Encrypt future native credential saves? Keep the key off flash and supply it on every boot. Prior copies remain readable.' : 'Allow new saves to contain plaintext credentials?')) return;
      if (input.dataset.setting === 'upstream_enabled' && input.checked &&
          !window.confirm('Allow official releases for this agent? Automatic updates run at 04:00 when enabled. Releases may be untested on Unraid.')) return;
      if (input.dataset.reserve && !input.reportValidity()) return;
      const pin = input.matches('[data-release]') && input.value === 'pin';
      const version = pin && window.prompt('Enter a numeric version such as 1.2.3');
      if (pin && !version) return;
      const change = input.dataset.reserve ? {[input.dataset.reserve]: input.valueAsNumber}
        : pin ? {release_policy: {pinned: version}}
        : input.matches('[data-release]')
        ? {release_policy: input.selectedOptions[0].dataset.pin ? {pinned: input.value} : input.value}
        : input.matches('[data-profile]')
        ? (input.value === 'inherit' ? {inherit_profile: true} : {save_profile: input.value})
        : {[input.dataset.setting]: input.checked};
      await request({action: 'settings', tool: input.closest('fieldset')?.dataset.tool, ...change});
      message.textContent = 'Settings saved.';
    } catch (error) { message.textContent = error.message; }
    finally { await finishSubmission(input); }
  });
  function control(parent, label, run) {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = label;
    button.addEventListener('click', run);
    parent.append(button);
    return button;
  }
  async function changeSession(panel, offset, payload, question) {
    if (panel.hasAttribute('aria-busy') || (question && !window.confirm(question))) return;
    panel.setAttribute('aria-busy', 'true');
    const tool = panel.closest('[data-tool]').dataset.tool;
    message.textContent = 'Updating session…';
    try {
      await request({action: 'session', payload: {tool, ...payload, ...(question ? {confirm: true} : {})}});
      message.textContent = ['create','resume','retry'].includes(payload.action)
        ? 'Terminal started. Check Herdr and refresh after the agent reports its session.' : 'Session updated.';
    } catch (error) { message.textContent = error.message; }
    finally {
      panel.removeAttribute('aria-busy');
      if (!panel.hidden) await sessions(panel, offset);
      await refresh();
    }
  }
  function launchSession(panel, offset, payload, preferences) {
    const choice = panel.querySelector('[data-restricted]');
    let mode = 'native permissions';
    if (choice) {
      payload.restricted = choice.checked || preferences?.restricted === true;
      if (payload.restricted) mode = panel.closest('[data-tool]').dataset.tool === 'claude'
        ? 'plan mode' : 'a read-only sandbox with on-request approvals';
    }
    changeSession(panel, offset, payload, 'Launch as root using ' + mode +
      '? Trusted project code and extensions can run on startup.');
  }
  function sessionControls(card, panel, offset, entry, tool) {
    const {instance, intent, alias, group, project} = entry.recovery;
    const id = entry.session_id;
    const submit = (action, fields, question) => changeSession(panel, offset, {id, action, ...fields}, question);
    control(card, 'Rename or group', () => {
      const name = window.prompt('Display name (blank to reset)', alias || '');
      if (name === null) return;
      const category = window.prompt('Group (blank to clear)', group || '');
      if (category !== null) submit('organize', {name: name.trim() || null, group: category.trim() || null});
    });
    function managed(label, run, kind = 'launch') {
      const button = control(card, label, run);
      button.dataset.sessionControl = kind;
      button.disabled = panel.hasAttribute('data-no-core') || (kind === 'launch' && panel.hasAttribute('data-no-launch'));
    }
    if (instance) managed('Stop', () => submit('stop', {instance}, 'Stop ' + id + ' in Herdr? Unsaved work may be lost.'), 'stop');
    if (['closed','review','pending'].includes(intent) && !['running','resuming'].includes(entry.state)) {
      const closed = intent === 'closed';
      managed(closed ? 'Resume' : 'Retry', () => launchSession(panel, offset, {id, action: closed ? 'resume' : 'retry'}, entry.recovery.preferences));
      if (intent === 'pending' && ['claude','codex'].includes(tool)) managed('Remap', () => {
        const cwd = window.prompt('New absolute project directory', project);
        if (cwd) submit('remap', {cwd}, 'Allow automatic recovery as root in ' + cwd + '?');
      });
    }
    if (['pending','review'].includes(intent)) control(card, 'Dismiss', () =>
      submit('dismiss', {}, 'Exclude this session from recovery? Its transcript will be kept.'));
  }
  function displaySessions(panel) {
    const active = root.querySelector('[data-view="Sessions"]').getAttribute('aria-pressed') === 'true';
    const section = panel.closest('[data-tool]');
    const wasHidden = panel.hidden;
    section.hidden = active && panel.hasAttribute('data-unavailable');
    panel.hidden = !active || section.hidden;
    if (panel.hidden) panel.querySelector('[data-rows]').replaceChildren();
    else if (wasHidden) sessions(panel, 0);
  }
  async function sessions(panel, offset) {
    const rows = panel.querySelector('[data-rows]');
    const tool = panel.closest('[data-tool]').dataset.tool;
    const loading = document.createElement('p');
    const count = panel.querySelector('[data-count]');
    count.textContent = 'Loading…';
    loading.hidden = true;
    rows.replaceChildren(loading);
    try {
      const report = await request({action: 'sessions', tool, offset});
      if (!rows.contains(loading)) return;
      rows.replaceChildren();
      count.textContent = report.total + (report.total === 1 ? ' session' : ' sessions');
      if (!report.sessions.length) rows.textContent = offset ? 'No more sessions.' : 'No tracked sessions yet.';
      const group = entry => entry.recovery?.group || '';
      const rank = entry => ['running','resuming'].includes(entry.state) ? 0 :
        ['review','pending'].includes(entry.recovery?.intent) ? 1 : 2;
      report.sessions.sort((a, b) => rank(a) - rank(b) || group(a).localeCompare(group(b)) || b.last_activity - a.last_activity);
      for (const entry of report.sessions) {
        const card = document.createElement('article');
        const info = document.createElement('dl');
        const heading = document.createElement('strong');
        const state = entry.state === 'resuming' ? 'Resume requested · unconfirmed' : entry.state;
        heading.textContent = entry.recovery?.alias || entry.cwd;
        const line = document.createElement('div');
        line.className = 'aim-between';
        const health = document.createElement('div');
        health.className = 'aim-health';
        health.append(document.createElement('span'));
        const intent = entry.recovery?.intent;
        const review = ['pending','review'].includes(intent);
        indicator(health, 'span', state + (review ? ' · ' + intent : ''),
          review || ['unconfirmed','resuming','interrupted'].includes(entry.state) ? 'warn' :
          entry.state === 'running' ? 'good' : 'neutral');
        const time = document.createElement('time');
        time.textContent = date(entry.last_activity);
        line.append(health, time);
        const details = document.createElement('details');
        const summary = document.createElement('summary');
        summary.append(heading);
        details.append(summary, info);
        card.append(line, details);
        field(info, 'Session', entry.session_id);
        field(info, 'Working directory', entry.cwd);
        if (entry.recovery) {
          const {alias, group, name, preferences, attempts, next} = entry.recovery;
          if (alias) field(info, 'Display name', alias);
          if (group) field(info, 'Group', group);
          if (name) field(info, 'Terminal', name);
          if (preferences?.restricted) field(info, 'Launch mode', tool === 'claude' ? 'Plan' : 'Read-only · on-request approvals');
          if (preferences?.model) field(info, 'Model', preferences.model);
          if (preferences?.effort) field(info, 'Effort', preferences.effort);
          if (attempts) field(info, 'Retry count', attempts);
          if (next && entry.recovery.intent === 'pending') field(info, 'Next check', date(next));
          field(info, 'Recovery', entry.recovery.intent);
          if (entry.recovery.project !== entry.cwd) field(info, 'Recovery directory', entry.recovery.project);
          if (entry.recovery.title) field(info, 'Title', entry.recovery.title);
        }
        field(info, 'Last observed', date(entry.last_activity) + ' · ' + entry.state);
        for (const [label, value] of [['ID', entry.session_id], ['directory', entry.cwd], ['resume command', entry.resume]]) {
          if (value == null) continue;
          control(details, 'Copy ' + label, async () => {
            try {
              await navigator.clipboard.writeText(value);
              message.textContent = 'Copied ' + label + '.';
            } catch { window.prompt('Copy ' + label, value); }
          });
        }
        if (entry.recovery) sessionControls(card, panel, offset, entry, tool);
        rows.append(card);
      }
      if (offset) control(rows, 'Previous', () => sessions(panel, Math.max(0, offset - 20)));
      if (offset + report.sessions.length < report.total) control(rows, 'Next', () => sessions(panel, offset + report.sessions.length));
    } catch (error) {
      if (rows.contains(loading)) {
        count.textContent = 'Sessions unavailable';
        rows.textContent = error.message;
      }
    }
  }
  root.querySelectorAll('[data-sessions]').forEach(panel => {
    panel.setAttribute('data-unavailable', '');
    panel.querySelector('[data-create]').addEventListener('click', () => {
      const cwd = panel.querySelector('[data-cwd]');
      const model = panel.querySelector('[data-model]');
      if (!cwd.reportValidity() || (model && !model.reportValidity())) return;
      launchSession(panel, 0, {action: 'create', cwd: cwd.value, model: model?.value || null,
        effort: panel.querySelector('[data-effort]')?.value || null});
    });
    panel.querySelector('[data-page]').addEventListener('click', () => sessions(panel, 0));
  });
  const installSkills = root.querySelector('[data-install-skills]');
  let skillTools = {};
  function sourceKey({path, identity, machine, strict, manual}) {
    return JSON.stringify([path, identity, machine || '', strict, manual]);
  }
  function renderSkillshare(tools) {
    skillTools = tools;
    const panels = [...root.querySelectorAll('[data-skillshare]')];
    const candidates = panels.filter(panel => tools[panel.dataset.skillshare]?.settings);
    const host = candidates.find(panel => tools[panel.dataset.skillshare].settings.enabled) || candidates[0];
    const reports = Object.values(tools).map(agent => agent.skillshare || {});
    const shared = reports.find(sync => sync.version) || reports.find(sync => sync.target);
    const busy = reports.some(sync => sync.busy);
    const connected = candidates.filter(panel => tools[panel.dataset.skillshare].settings.skillshare);
    const reviews = reports.filter(sync => sync.revision && (sync.pending || sync.conflicts?.length)).length;
    installSkills.dataset.tool = host?.dataset.skillshare || '';
    installSkills.disabled = busy || !host;
    installSkills.textContent = shared?.version ? 'Reinstall CLI' : 'Install shared CLI';
    root.querySelector('[data-cli-state]').textContent = shared?.version ? 'Skillshare ' + shared.version :
      shared ? 'Skillshare ' + shared.target + ' · Not installed in RAM' : 'CLI status unavailable';
    root.querySelector('[data-sync-summary]').textContent = [
      connected.length + ' connected', reviews ? reviews + (reviews === 1 ? ' needs review' : ' need review') : '', busy ? 'Working…' : ''
    ].filter(Boolean).join(' · ');
    const inactive = [];
    for (const panel of panels) {
      const agent = tools[panel.dataset.skillshare];
      const config = agent?.settings?.skillshare;
      const sync = agent?.skillshare || {};
      const ready = agent?.settings?.initialized && agent.settings.enabled;
      const conflicts = sync.revision ? sync.conflicts || [] : [];
      const review = sync.revision && (sync.pending || conflicts.length);
      panel.hidden = Boolean(agent?.settings && !ready && !config && !sync.error && !review && !panel.dataset.edited);
      if (panel.hidden) inactive.push(panel.querySelector('legend').textContent);
      panel.dataset.revision = sync.revision || '';
      const identifier = panel.querySelector('[data-review-id]');
      identifier.hidden = !review;
      identifier.querySelector('code').textContent = review ? sync.revision : '';
      const reuse = panel.querySelector('[data-reuse]');
      const choices = connected.filter(other => other !== panel);
      reuse.closest('label').hidden = !choices.length;
      if (document.activeElement !== reuse) {
        reuse.replaceChildren(new Option('Choose an agent…', ''), ...choices.map(other =>
          new Option(other.querySelector('legend').textContent, other.dataset.skillshare)));
      }
      if (config && panel.dataset.submitted === sourceKey(config)) {
        delete panel.dataset.edited;
        delete panel.dataset.submitted;
      }
      if (!panel.dataset.edited) {
        panel.querySelector('[data-source]').value = config?.path || '';
        panel.querySelector('[data-identity]').value = config?.identity || '';
        const machine = panel.querySelector('[data-machine]');
        if (machine) machine.value = config?.machine || '';
        panel.querySelector('[data-strict]').checked = Boolean(config?.strict);
        panel.querySelector('[data-manual]').checked = Boolean(config?.manual);
      }
      panel.querySelector('[data-reset-source]').hidden = !panel.dataset.edited;
      panel.querySelector('[data-source-form]').hidden = !ready;
      panel.querySelector('[data-source-title]').textContent = config ? 'Edit source and review policy' : 'Connect source';
      panel.querySelector('[data-sync-manage]').hidden = !config;
      const state = !agent?.settings ? 'Status unavailable' : conflicts.length ? 'Local conflicts' :
        sync.error ? 'Check failed' : review ? 'Review required' : !ready ? 'Agent inactive' :
        !config ? 'Not connected' : sync.paused ? 'Auto-apply paused' : config.manual ? 'Manual' : 'Automatic';
      indicator(panel, '[data-sync-badge]', state, sync.error || !agent?.settings ? 'bad' :
        review || sync.paused ? 'warn' : config && ready ? 'good' : 'neutral');
      panel.querySelector('[data-sync-state]').textContent = [
        config ? config.path + ' · ' + config.identity : '',
        config?.machine ? 'Machine folder · machines/' + config.machine : '',
        config?.strict ? 'Review every change' : '',
        !agent?.settings ? 'Check Overview.' : !ready ? 'Set up and enable this agent first.' : '',
        sync.error || (sync.checked ? (sync.action === 'install' ? 'Installer ran ' : 'Last check ') + date(sync.checked) : ''),
        panel.dataset.edited ? 'Unsaved source edits. Sync and review use the saved source.' : ''
      ].filter(Boolean).join('\n');
      panel.querySelector('[data-review]').textContent = review ? [
        conflicts.length ? 'Local edits (' + conflicts.length + ')\n' + conflicts.join('\n') : '',
        sync.changes?.length ? 'Source changes (' + sync.changes.length + ')\n' + sync.changes.join('\n') : '',
        'Inspect these files before confirming.'
      ].filter(Boolean).join('\n\n') : '';
      panel.querySelectorAll('[data-sync]').forEach(button => {
        const action = button.dataset.sync;
        const resolution = ['adopt','reapply','relinquish'].includes(action);
        if (resolution || action === 'approve') {
          button.hidden = !review || (resolution ? !conflicts.length : conflicts.length > 0 || !sync.pending);
        }
        if (action === 'sync') button.hidden = !config;
        button.disabled = busy || (action !== 'disable' && !ready) ||
          (action !== 'trust' && !config) || (action === 'rollback' && !sync.rollback);
      });
    }
    const note = root.querySelector('[data-inactive-agents]');
    note.hidden = !inactive.length;
    note.textContent = 'Set up and enable these agents before connecting a source — ' + inactive.join(', ');
  }
  installSkills.addEventListener('click', async () => {
    const tool = installSkills.dataset.tool;
    if (submitting || !tool || !window.confirm('Download and verify the shared Skillshare CLI using ' +
        tool + ' storage and RAM reserves? This does not enable sync.')) return;
    submitting++;
    installSkills.disabled = true;
    try {
      await request({action: 'skillshare', payload: {tool, action: 'install', confirm: true}});
      message.textContent = 'Skillshare installation started.';
    } catch (error) { message.textContent = error.message; }
    finally { await finishSubmission(installSkills); }
  });
  root.querySelectorAll('[data-skillshare]').forEach(panel => {
    const markEdited = () => {
      delete panel.dataset.submitted;
      panel.dataset.edited = 'yes';
      panel.querySelector('[data-reset-source]').hidden = false;
    };
    panel.addEventListener('input', event => {
      if (!event.target.matches('[data-reuse]')) markEdited();
    });
    panel.querySelector('[data-reuse]').addEventListener('change', event => {
      const source = skillTools[event.target.value]?.settings?.skillshare;
      event.target.value = '';
      if (!source) return;
      panel.querySelector('[data-source]').value = source.path;
      panel.querySelector('[data-identity]').value = source.identity;
      const machine = panel.querySelector('[data-machine]');
      if (machine) machine.value = source.machine || '';
      markEdited();
    });
    panel.querySelector('[data-reset-source]').addEventListener('click', () => {
      delete panel.dataset.edited;
      renderSkillshare(skillTools);
    });
    panel.addEventListener('click', async event => {
      const button = event.target.closest('[data-sync]');
      if (!button || submitting) return;
      const action = button.dataset.sync;
      const payload = {tool: panel.dataset.skillshare, action, confirm: true};
      const prompts = {
        disable: 'Stop synchronization and keep local files?',
        approve: 'Apply this reviewed revision, including any removals?',
        adopt: 'Keep all local edits as the new baseline and pause automatic changes?',
        reapply: 'Replace local conflicts with this revision? The prior files remain available for rollback.',
        relinquish: 'Keep all conflicting files local and exclude them from future sync and rollback?',
        rollback: 'Restore the previous managed files and require review of future changes?'
      };
      if (action === 'trust') {
        const machine = panel.querySelector('[data-machine]');
        if ((machine && !machine.reportValidity()) || !panel.querySelector('[data-source]').reportValidity() ||
            !panel.querySelector('[data-identity]').reportValidity()) return;
        payload.source = {path: panel.querySelector('[data-source]').value.trim(),
          identity: panel.querySelector('[data-identity]').value.trim(),
          strict: panel.querySelector('[data-strict]').checked,
          manual: panel.querySelector('[data-manual]').checked};
        if (machine?.value) payload.source.machine = machine.value;
        prompts.trust = 'Trust ' + payload.source.identity + ' at ' + payload.source.path +
          (payload.source.machine ? ' with machines/' + payload.source.machine : '') + ' for ' + payload.tool +
          (payload.source.strict ? ' with review before changes?' : ' and apply trusted changes immediately?');
      }
      if (['approve','adopt','reapply','relinquish'].includes(action)) payload.revision = panel.dataset.revision;
      if (prompts[action] && !window.confirm(prompts[action])) return;
      submitting++;
      button.disabled = true;
      try {
        await request({action: 'skillshare', payload});
        if (action === 'trust') {
          panel.dataset.submitted = sourceKey(payload.source);
        }
        if (action === 'disable') {
          delete panel.dataset.edited;
          delete panel.dataset.submitted;
        }
        message.textContent = 'Skillshare job started.';
      } catch (error) { message.textContent = error.message; }
      finally { await finishSubmission(button); }
    });
  });
  const providerField = name => document.getElementById('aim-' + name);
  const providerResult = providerField('result');
  let registry = {providers: {}, agents: {}};
  function showAssignment() {
    const agent = providerField('agent').value;
    const current = registry.agents[agent];
    providerField('assignment').textContent = current
      ? [current.provider, registry.providers[current.provider].endpoint, current.model || registry.providers[current.provider].model,
          current.encrypted ? 'Encrypted key' : current.has_key ? 'Private key file' : 'Keyless'].join(' · ')
      : 'No assigned endpoint';
    providerField('override').value = current?.model || '';
    providerField('encrypt').checked = Boolean(current?.encrypted);
    providerField('key').value = '';
    providerField('models').replaceChildren();
    providerResult.textContent = '';
  }
  function showEndpoint() {
    const name = providerField('saved').value;
    const saved = Object.hasOwn(registry.providers, name) ? registry.providers[name] : null;
    providerField('name').value = name;
    providerField('api').value = saved?.api || 'chat';
    providerField('url').value = saved?.endpoint || '';
    providerField('default').value = saved?.model || '';
    providerField('key').value = '';
  }
  async function providerRequest(operation) {
    const field = name => providerField(name).value.trim();
    const tool = field('agent');
    const name = field('saved');
    const payload = {operation};
    const controls = root.querySelectorAll('#aim-providers fieldset');
    if (controls[0].disabled) return;
    if (operation === 'save') Object.assign(payload, {name: field('name'), api: field('api'), endpoint: field('url'), model: field('default')});
    if (operation === 'test' || operation === 'disconnect') payload.tool = tool;
    if (operation === 'remove') payload.name = name;
    if (operation === 'assign') {
      if (!name) { providerResult.textContent = 'Select a saved provider first.'; return; }
      const key = field('key') || null;
      if (!window.confirm('Replace the assignment for ' + tool + ' with ' + registry.providers[name].endpoint +
          (key ? ' and the new API key?' : ' without a key?'))) return;
      providerField('key').value = '';
      Object.assign(payload, {tool, provider: name, endpoint: registry.providers[name].endpoint, api: registry.providers[name].api, key, model: field('override') || null, encrypted: providerField('encrypt').checked, confirm: true});
    }
    if (operation === 'disconnect' || operation === 'remove') {
      if (!window.confirm('Remove ' + (operation === 'remove' ? name : 'the assignment and key for ' + tool) + '?')) return;
      if (operation === 'disconnect') payload.confirm = true;
    }
    controls.forEach(control => { control.disabled = true; });
    try {
      const result = await request({action: 'providers', payload});
      if (operation === 'test') {
        providerField('models').replaceChildren(...result.models.map(model => new Option(model, model)));
        providerResult.textContent = 'Connected · ' + result.models.length + ' models · configured model ' + (result.listed ? 'listed' : 'not listed');
        return;
      }
      registry = result;
      const saved = providerField('saved');
      saved.replaceChildren(new Option('New provider', ''), ...Object.keys(result.providers).map(id => new Option(id, id)));
      saved.value = operation === 'save' ? payload.name : Object.hasOwn(registry.providers, name) ? name : '';
      showEndpoint();
      showAssignment();
      if (operation !== 'list') providerResult.textContent = 'Saved.';
    } catch (error) { providerResult.textContent = error.message; }
    finally { controls.forEach(control => { control.disabled = false; }); }
  }
  providerField('saved').addEventListener('change', showEndpoint);
  providerField('agent').addEventListener('change', showAssignment);
  root.querySelectorAll('[data-provider]').forEach(button => button.addEventListener('click', () => providerRequest(button.dataset.provider)));
  root.querySelectorAll('[data-view]').forEach(tab => tab.addEventListener('click', () => {
    providerField('key').value = '';
    if (tab.dataset.view === 'Providers') providerRequest('list');
    root.querySelectorAll('[data-view]').forEach(other => other.setAttribute('aria-pressed', String(other === tab)));
    root.querySelector('#agent-tools').hidden = ['Settings', 'Herdr', 'Providers', 'Skillshare'].includes(tab.dataset.view);
    root.querySelectorAll('[data-panel]').forEach(panel => { if (!panel.matches('[data-sessions]')) panel.hidden = panel.dataset.panel !== tab.dataset.view; });
    root.querySelectorAll('[data-sessions]').forEach(displaySessions);
  }));
  root.addEventListener('click', async event => {
    const button = event.target.closest('[data-action], [data-herdr], #save-retention, #save-interval, #save-diagnostics, #test-notification');
    if (!button) return;
    button.disabled = true;
    submitting++;
    try {
      if (button.dataset.herdr) {
        const choice = button.dataset.herdr;
        const prompt = choice === 'enable'
          ? 'Download and enable Herdr Core? Connected clients get root shell access. Automatic recovery requires separate permission after setup.'
          : 'Stop idle Core, disable startup and clear automatic recovery permissions? Saved sessions will be preserved.';
        if (!window.confirm(prompt)) return;
        await request({action: 'herdr', choice, confirm: true});
        message.textContent = 'Herdr request queued.';
      } else if (button.id === 'save-retention') {
        if (!retention.reportValidity()) return;
        await request({action: 'settings', closed_session_days: retention.valueAsNumber});
        retentionEdited = false;
        message.textContent = 'Session retention saved.';
      } else if (button.id === 'test-notification') {
        await request({action: 'test-notification'});
        message.textContent = 'Test notification sent to Unraid.';
      } else if (button.id === 'save-diagnostics') {
        if (options.some(input => !input.reportValidity())) return;
        const values = Object.fromEntries(options.map(input => [input.name, input.type === 'checkbox' ? input.checked : input.type === 'number' ? input.valueAsNumber : input.value]));
        await request({action: 'settings', diagnostics: values});
        dirty = false;
        message.textContent = 'Notification and log settings saved.';
      } else if (button.id === 'save-interval') {
        await request({action: 'settings', backup_interval_minutes: Number(interval.value)});
        intervalEdited = false;
        message.textContent = 'Backup interval saved.';
      } else {
        const section = button.closest('fieldset');
        const body = {action: button.dataset.action, tool: section.dataset.tool};
        if (body.action === 'initialize' && !window.confirm('Initialize or adopt ' + body.tool + '? This can take over its legacy schedules and configure hooks.')) return;
        if (body.action === 'accept-version') {
          body.version = button.dataset.version;
          if (!window.confirm('Accept ' + body.version + ' and release all pending recovery points for this agent to normal retention?')) return;
          body.confirm = true;
        }
        if (['restore-version', 'rollback'].includes(body.action)) {
          body.version = button.dataset.version;
          if (!window.confirm('Switch ' + body.tool + ' to ' + body.version + '? This changes the program only. Older releases may be incompatible with current data. Close active sessions first.')) return;
          body.confirm = true;
        }
        if (body.action === 'cleanup') {
          if (!window.confirm(button.textContent + ' from ' + body.tool + '?\nThis permanently removes the selected data.')) return;
          Object.assign(body, {kind: button.dataset.kind, identifier: button.dataset.identifier, confirm: true});
        }
        if (body.action === 'storage') {
          body.destination = section.querySelector('[data-destination]').value.trim();
          body.choice = section.querySelector('[data-choice]').value;
          if (!body.destination) throw new Error('Enter a destination folder.');
          const explanation = {
            'move': 'Copy the saved data and switch to this new folder?',
            'keep-live': 'Save the current live state here? The current destination becomes the previous recovery point. Its older recovery point may be removed.',
            'restore-destination': 'Replace live state with this folder’s saved state? Close all sessions first. The original storage will retain a copy of your live state.'
          };
          if (!window.confirm(explanation[body.choice] + '\n' + body.destination)) return;
        }
        if (body.action === 'initialize' && body.tool === 'codex') body.host_execution_opt_in = section.querySelector('[data-host-consent]').checked;
        const result = await request(body);
        const identifier = result.job_identifier || result.jobs?.[0]?.receipt?.job_identifier;
        message.textContent = identifier ? `Job started: ${identifier}` : 'Request accepted.';
      }
    } catch (error) { message.textContent = error.message; }
    finally { await finishSubmission(button); }
  });
  refresh();
  const timer = setInterval(refresh, 5000);
  window.addEventListener('pagehide', () => clearInterval(timer), {once: true});
})();
