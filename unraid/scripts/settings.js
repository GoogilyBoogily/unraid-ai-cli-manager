(() => {
  'use strict';
  const root = document.getElementById('ai-cli-manager');
  const message = document.getElementById('manager-message');
  const interval = document.getElementById('backup-interval');
  const csrf = root.dataset.csrf;
  const diagnostics = root.querySelector('#manager-diagnostics');
  const options = [...diagnostics.querySelectorAll('input')];
  const retention = root.querySelector('#retention-days');
  let retentionEdited = false;
  retention.addEventListener('input', () => { retentionEdited = true; });
  let pending = false;
  let dirty = false;
  diagnostics.addEventListener('input', () => { dirty = true; });
  async function request(body) {
    const response = await fetch('/plugins/ai-cli-manager/include/actions.php', {
      method: 'POST', credentials: 'same-origin',
      headers: {'Content-Type': 'application/json', 'X-CSRF-Token': csrf},
      body: JSON.stringify({...body, csrf_token: csrf})
    });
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
  async function refresh() {
    if (pending) return;
    pending = true;
    try {
      const status = await request({action: 'status', tool: 'all'});
      if (!retentionEdited) retention.value = status.closed_session_days;
      if (!dirty) {
        for (const input of options) {
          input[input.type === 'checkbox' ? 'checked' : 'value'] = status.diagnostics[input.name];
        }
        diagnostics.disabled = false;
      }
      const profile = root.querySelector('[data-profile]');
      if (document.activeElement !== profile) profile.value = status.save_profile;
      if (document.activeElement !== interval) interval.value = status.backup_interval_minutes;
      root.querySelectorAll('fieldset[data-tool]').forEach(section => {
        const tool = status.tools[section.dataset.tool];
        const list = section.querySelector('[data-status]');
        list.replaceChildren();
        const events = section.querySelector('[data-events]');
        events.replaceChildren();
        if (tool.status_unavailable) {
          field(list, 'Status unavailable', tool.errors.map(error => error.error).join(' '));
          section.querySelectorAll('input, select, button').forEach(control => {
            control.disabled = control.dataset.action !== 'initialize' && !control.hasAttribute('data-host-consent');
          });
          section.querySelector('[data-usage]').replaceChildren();
          section.querySelector('[data-rows]').replaceChildren();
          return;
        }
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
        section.querySelectorAll('[data-setting]').forEach(input => {
          input.checked = tool.settings[input.dataset.setting];
          input.disabled = busy || (input.dataset.setting === 'enabled' && !tool.settings.initialized);
        });
        section.querySelectorAll('[data-action]').forEach(button => {
          button.disabled = busy || (button.dataset.action !== 'initialize' && !tool.settings.initialized);
        });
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
        restore.hidden = !tool.version_mismatch;
        restore.dataset.version = tool.configured_version || '';
        showUsage(section, tool.storage_usage, busy);
        field(list, 'State', tool.readiness.replaceAll('_', ' ') + ' / ' + tool.operation);
        if (tool.session_recovered) field(list, 'Session recovery', 'A damaged index was preserved in RAM. Review it before reboot.');
        if (tool.session_warning) field(list, 'Session metadata', 'Tracking failed. Check the index and hook input before recovery.');
        field(list, 'Operational', tool.operational ? 'Yes' : 'No');
        field(list, 'Authentication', {file_present: 'Credential file present, sign-in unverified', missing_or_external: 'No local credential file. Check terminal sign-in.', invalid: 'Invalid credential file', unknown: 'Unknown'}[tool.authentication]);
        field(list, 'Conversation state', {state_ready: 'Ready for a resume attempt', previous_generation: 'Previous recovery point', unavailable: 'Unavailable'}[tool.conversation_recovery]);
        field(list, 'Accepting new sessions', tool.accepting_sessions ? 'Yes' : 'Wait or review status');
        field(list, 'Installed release', tool.vendor_approved ? 'Approved' : 'Outside approved catalog');
        if (tool.job?.refusal) field(list, 'Request declined', tool.job.refusal);
        if (tool.log_error || tool.job?.diagnostic_error) field(list, 'Notification or log error', tool.log_error || tool.job.diagnostic_error);
        field(list, 'Installed / cached', `${tool.versions.installed || 'Missing'} / ${tool.versions.cached || 'Missing'}`);
        if (section.dataset.tool === 'codex') field(list, 'Running daemon', tool.versions.daemon.join(', ') || 'Not running');
        field(list, 'Configured version', tool.configured_version || 'No approved target');
        if (tool.version_mismatch) field(list, 'Version mismatch', 'Installed version differs from the selected release.');
        if (tool.update_deferred) field(list, 'Automatic update', tool.deferral_reason === 'busy' ? 'Queued behind another job' : 'Waiting for sessions to exit or update checks to pass');
        field(list, 'Filesystem monitor', tool.monitor?.error || (tool.monitor?.watching ? (tool.monitor.pending ? 'Save pending' : 'Watching') : 'Inactive'));
        field(list, 'Agent hooks', tool.hook_health === 'Awaiting trust' ? 'Review with /hooks in Codex' : tool.hook_health);
        field(list, 'Storage', tool.storage_path);
        if (Number.isFinite(tool.storage_available_bytes)) field(list, 'Available space', (tool.storage_available_bytes / 1073741824).toFixed(2) + ' GiB');
        field(list, 'Last successful save', date(tool.last_successful_backup));
        if (tool.persistence_method) field(list, 'Last save method', tool.persistence_method === 'hardlink' ? 'Incremental with hardlinks' : 'Independent copy');
        if (tool.last_backup_package_error) field(list, 'Package warning', 'The last save used a cached package. Check the live installation.');
        if (tool.recovery_warning) field(list, 'Recovery warning', 'Restored a previous generation. Check recent conversations and sign in again if needed.');
        field(list, 'Last successful update', date(tool.last_successful_update));
        field(list, 'Restart required', tool.restart_required ? 'Finish active work before restarting (' + Object.keys(tool.restart_reasons).filter(key => tool.restart_reasons[key]).join(', ') + ')' : 'No');
        field(list, 'Native update policy', tool.native_update_policy.configured ? 'Configured' : 'Check configuration');
        if (tool.errors.length) field(list, 'Needs attention', tool.errors.map(error => `${error.code}: ${error.error}`).join('\n'));
        if (tool.job) field(list, 'Last job', `${tool.job.job_identifier}: ${tool.job.state}`);
      });
    } catch (error) { message.textContent = error.message; }
    finally { pending = false; }
  }
  root.addEventListener('change', async event => {
    const input = event.target.closest('[data-setting], [data-profile], [data-release]');
    if (!input) return;
    input.disabled = true;
    try {
      const change = input.matches('[data-release]')
        ? {release_policy: input.selectedOptions[0].dataset.pin ? {pinned: input.value} : input.value}
        : input.matches('[data-profile]')
        ? (input.value === 'inherit' ? {inherit_profile: true} : {save_profile: input.value})
        : {[input.dataset.setting]: input.checked};
      await request({action: 'settings', tool: input.closest('fieldset')?.dataset.tool, ...change});
      message.textContent = 'Settings saved.';
    } catch (error) { message.textContent = error.message; }
    finally { input.disabled = false; }
    await refresh();
  });
  function control(parent, label, run) {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = label;
    button.addEventListener('click', run);
    parent.append(button);
  }
  async function sessions(panel, offset) {
    const rows = panel.querySelector('[data-rows]');
    const tool = panel.closest('[data-tool]').dataset.tool;
    const loading = document.createElement('p');
    loading.textContent = 'Loading…';
    rows.replaceChildren(loading);
    try {
      const report = await request({action: 'sessions', tool, offset});
      if (!rows.contains(loading)) return;
      rows.replaceChildren();
      if (!report.sessions.length) rows.textContent = 'No tracked sessions on this page.';
      for (const entry of report.sessions) {
        const card = document.createElement('article');
        const info = document.createElement('dl');
        field(info, 'Session', entry.session_id);
        field(info, 'Working directory', entry.cwd);
        field(info, 'Last observed', date(entry.last_activity) + ' · ' + entry.state);
        card.append(info);
        for (const [label, value] of [['ID', entry.session_id], ['directory', entry.cwd], ['resume command', entry.resume]]) {
          control(card, 'Copy ' + label, async () => {
            try {
              await navigator.clipboard.writeText(value);
              message.textContent = 'Copied ' + label + '.';
            } catch { window.prompt('Copy ' + label, value); }
          });
        }
        rows.append(card);
      }
      if (offset) control(rows, 'Previous', () => sessions(panel, Math.max(0, offset - 20)));
      if (offset + report.sessions.length < report.total) control(rows, 'Next', () => sessions(panel, offset + report.sessions.length));
    } catch (error) { if (rows.contains(loading)) rows.textContent = error.message; }
  }
  root.querySelectorAll('[data-sessions]').forEach(panel => {
    panel.addEventListener('toggle', () => {
      if (panel.open) sessions(panel, 0);
      else panel.querySelector('[data-rows]').replaceChildren();
    });
    panel.querySelector('[data-page]').addEventListener('click', () => sessions(panel, 0));
  });
  root.querySelectorAll('[data-view]').forEach(tab => tab.addEventListener('click', () => {
    root.querySelectorAll('[data-view]').forEach(other => other.setAttribute('aria-pressed', String(other === tab)));
    root.querySelectorAll('[data-panel]').forEach(panel => { panel.hidden = panel.dataset.panel !== tab.dataset.view; });
    root.querySelectorAll('[data-sessions]').forEach(panel => { panel.open = false; });
  }));
  root.addEventListener('click', async event => {
    const button = event.target.closest('[data-action], #save-retention, #save-interval, #save-diagnostics, #test-notification');
    if (!button) return;
    button.disabled = true;
    try {
      if (button.id === 'save-retention') {
        if (!retention.reportValidity()) return;
        await request({action: 'settings', closed_session_days: retention.valueAsNumber});
        retentionEdited = false;
        message.textContent = 'Session retention saved.';
      } else if (button.id === 'test-notification') {
        await request({action: 'test-notification'});
        message.textContent = 'Test notification sent to Unraid.';
      } else if (button.id === 'save-diagnostics') {
        if (options.some(input => !input.reportValidity())) return;
        const values = Object.fromEntries(options.map(input => [input.name, input.type === 'checkbox' ? input.checked : input.valueAsNumber]));
        await request({action: 'settings', diagnostics: values});
        dirty = false;
        message.textContent = 'Notification and log settings saved.';
      } else if (button.id === 'save-interval') {
        await request({action: 'settings', backup_interval_minutes: Number(interval.value)});
        message.textContent = 'Backup interval saved.';
      } else {
        const section = button.closest('fieldset');
        const body = {action: button.dataset.action, tool: section.dataset.tool};
        if (body.action === 'initialize' && !window.confirm('Initialize or adopt ' + body.tool + '? This can take over its legacy schedules and configure hooks.')) return;
        if (body.action === 'restore-version') {
          body.version = button.dataset.version;
          if (!window.confirm('Switch ' + body.tool + ' to ' + body.version + '? This can downgrade your installation. Close active sessions first.')) return;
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
    finally { button.disabled = false; }
    await refresh();
  });
  refresh();
  const timer = setInterval(refresh, 5000);
  window.addEventListener('pagehide', () => clearInterval(timer), {once: true});
})();
