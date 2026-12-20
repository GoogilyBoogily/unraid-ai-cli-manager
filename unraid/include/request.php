<?php
declare(strict_types=1);

function ai_manager_request(array $request, bool $authenticated, string $method, string $expectedToken): array
{
    if (!$authenticated || $method !== 'POST' || $expectedToken === '' ||
        !is_string($request['csrf_token'] ?? null) || !hash_equals($expectedToken, $request['csrf_token'])) {
        throw new InvalidArgumentException('Authentication or CSRF validation failed');
    }
    $action = $request['action'] ?? null;
    $fields = [
        'accept-version' => ['tool', 'version', 'confirm'],
        'rollback' => ['tool', 'version', 'confirm'],
        'restore-version' => ['tool', 'version', 'confirm'],
        'usage' => ['tool'], 'cleanup' => ['tool', 'kind', 'identifier', 'confirm'],
        'storage' => ['tool', 'destination', 'choice'],
        'status' => ['tool'], 'job' => ['identifier'],
        'initialize' => ['tool', 'host_execution_opt_in'],
        'backup' => ['tool'], 'restore' => ['tool'], 'update' => ['tool'],
        'herdr' => ['choice', 'confirm'],
        'test-notification' => [], 'providers' => ['payload'], 'skillshare' => ['payload'],
        'session' => ['payload'], 'sessions' => ['tool', 'offset'],
        'settings' => ['closed_session_days', 'diagnostics', 'storage_reserve_mib', 'ram_reserve_mib', 'ram_reserve_percent', 'upstream_enabled', 'release_policy', 'defer_while_active', 'allow_root_recovery', 'encrypt_credentials', 'save_profile', 'inherit_profile', 'tool', 'enabled', 'automatic_updates', 'backup_interval_minutes'],
    ];
    if (!is_string($action) || !isset($fields[$action]) ||
        array_diff(array_keys($request), array_merge(['action', 'csrf_token'], $fields[$action]))) {
        throw new InvalidArgumentException('Unsupported request');
    }
    $tool = $request['tool'] ?? ($action === 'status' ? 'all' : null);
    if ($tool !== null && !in_array($tool, $action === 'status' ? ['claude', 'codex', 'opencode', 'pi', 'all'] : ['claude', 'codex', 'opencode', 'pi'], true)) {
        throw new InvalidArgumentException('Invalid tool');
    }
    foreach (['upstream_enabled', 'defer_while_active', 'allow_root_recovery', 'encrypt_credentials', 'enabled', 'automatic_updates', 'host_execution_opt_in'] as $field) {
        if (array_key_exists($field, $request) && !is_bool($request[$field])) {
            throw new InvalidArgumentException('Expected a boolean');
        }
    }
    if ($action === 'session') {
        $payload = $request['payload'] ?? null;
        if (!is_array($payload) || !in_array($payload['tool'] ?? null, ['claude','codex','opencode','pi'], true) ||
            !in_array($payload['action'] ?? null, ['create','organize','resume','retry','stop','remap','dismiss'], true) ||
            ($payload['action'] !== 'organize' && ($payload['confirm'] ?? null) !== true)) {
            throw new InvalidArgumentException('Confirm a supported session operation');
        }
        if (array_key_exists('restricted', $payload) &&
            (!is_bool($payload['restricted']) || !in_array($payload['tool'], ['claude','codex'], true) ||
             !in_array($payload['action'], ['create','resume','retry'], true))) {
            throw new InvalidArgumentException('Invalid launch mode');
        }
        return ['arguments' => ['session'], 'stdin' => json_encode($payload, JSON_THROW_ON_ERROR)];
    }
    if ($action === 'skillshare') {
        $payload = $request['payload'] ?? null;
        if (!is_array($payload) || ($payload['confirm'] ?? null) !== true ||
            !in_array($payload['tool'] ?? null, ['claude','codex','opencode','pi'], true) ||
            !in_array($payload['action'] ?? null, ['install','trust','disable','sync','approve','adopt','reapply','relinquish','rollback'], true)) {
            throw new InvalidArgumentException('Confirm a supported Skillshare operation');
        }
        return ['arguments' => ['skillshare'], 'stdin' => json_encode($payload, JSON_THROW_ON_ERROR)];
    }
    if ($action === 'providers') {
        $payload = $request['payload'] ?? null;
        if (!is_array($payload) || !in_array($payload['operation'] ?? null, ['list','save','assign','disconnect','test','remove'], true)) {
            throw new InvalidArgumentException('Invalid provider operation');
        }
        return ['arguments' => ['providers'], 'stdin' => json_encode($payload, JSON_THROW_ON_ERROR)];
    }
    if ($action === 'herdr') {
        if (($request['confirm'] ?? null) !== true || !in_array($request['choice'] ?? null, ['enable', 'disable'], true)) {
            throw new InvalidArgumentException('Confirm a supported Herdr operation');
        }
        return ['arguments' => ['__internal', 'herdr', $request['choice'], '--confirm'], 'stdin' => ''];
    }
    if ($action === 'test-notification') {
        return ['arguments' => ['__internal', 'test-notification'], 'stdin' => ''];
    }
    if ($action === 'job') {
        $identifier = $request['identifier'] ?? null;
        if (!is_string($identifier) || !preg_match('/\A[a-zA-Z0-9-]{1,128}\z/', $identifier)) {
            throw new InvalidArgumentException('Invalid job identifier');
        }
        return ['arguments' => ['__internal', 'job', '--identifier', $identifier], 'stdin' => ''];
    }
    $validVersion = static fn($value): bool => is_string($value) && strlen($value) <= 60 &&
        preg_match('~\A(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}\z~', $value) === 1;
    if ($action === 'settings') {
        if (array_key_exists('allow_root_recovery', $request) && $tool === null) {
            throw new InvalidArgumentException('Unsupported recovery consent');
        }
        $settings = array_intersect_key($request, array_flip($fields[$action]));
        if (array_key_exists('closed_session_days', $settings) &&
            ($tool !== null || !is_int($settings['closed_session_days']) || $settings['closed_session_days'] < 0 || $settings['closed_session_days'] > 365)) {
            throw new InvalidArgumentException('Invalid session retention');
        }
        if (array_key_exists('diagnostics', $settings)) {
            $options = $settings['diagnostics'];
            if ($tool !== null || !is_array($options) || array_diff(array_keys($options), ['saves','updates','initialization','recovery','persistent','size_kib','files','minimum_severity','session_summaries','cooldown_minutes']) ||
                (array_key_exists('minimum_severity', $options) && !in_array($options['minimum_severity'], ['normal','warning','alert'], true)) ||
                (array_key_exists('session_summaries', $options) && !is_bool($options['session_summaries'])) ||
                (array_key_exists('cooldown_minutes', $options) && (!is_int($options['cooldown_minutes']) || $options['cooldown_minutes'] < 0 || $options['cooldown_minutes'] > 1440)) ||
                !is_int($options['size_kib'] ?? null) || $options['size_kib'] < 16 || $options['size_kib'] > 4096 ||
                !is_int($options['files'] ?? null) || $options['files'] < 1 || $options['files'] > 10) {
                throw new InvalidArgumentException('Invalid diagnostic settings');
            }
            foreach (['saves', 'updates', 'initialization', 'recovery', 'persistent'] as $key) {
                if (!is_bool($options[$key] ?? null)) throw new InvalidArgumentException('Expected a boolean');
            }
        }
        if ((array_key_exists('save_profile', $settings) && !in_array($settings['save_profile'], ['fast', 'balanced', 'conservative'], true)) ||
            (array_key_exists('inherit_profile', $settings) && ($tool === null || $settings['inherit_profile'] !== true || isset($settings['save_profile'])))) {
            throw new InvalidArgumentException('Invalid save profile');
        }
        foreach (['storage_reserve_mib', 'ram_reserve_mib', 'ram_reserve_percent'] as $field) {
            if (array_key_exists($field, $settings) && ($tool === null || !is_int($settings[$field]) ||
                $settings[$field] < 0 || $settings[$field] > ($field === 'ram_reserve_percent' ? 100 : 4294967295))) {
                throw new InvalidArgumentException('Invalid update reserve');
            }
        }
        if (array_key_exists('release_policy', $settings)) {
            $policy = $settings['release_policy'];
            if ($tool === null || (!in_array($policy, ($tool === 'claude' ? ['latest_stable', 'latest'] : ['latest_stable']), true) &&
                !(is_array($policy) && array_keys($policy) === ['pinned'] && $validVersion($policy['pinned'])))) {
                throw new InvalidArgumentException('Invalid release policy');
            }
        }
        if (isset($settings['backup_interval_minutes']) && !in_array($settings['backup_interval_minutes'], [5, 15, 30, 60], true)) {
            throw new InvalidArgumentException('Invalid backup interval');
        }
        if ($tool === null && (isset($settings['encrypt_credentials']) || isset($settings['upstream_enabled']) || isset($settings['defer_while_active']) || isset($settings['enabled']) || isset($settings['automatic_updates']))) {
            throw new InvalidArgumentException('Select a tool');
        }
        return ['arguments' => ['__internal', 'settings'], 'stdin' => json_encode($settings, JSON_THROW_ON_ERROR)];
    }
    if (!is_string($tool)) {
        throw new InvalidArgumentException('Select a tool');
    }
    if ($action === 'sessions') {
        $offset = $request['offset'] ?? 0;
        if (!is_int($offset) || $offset < 0 || $offset > 1000000) throw new InvalidArgumentException('Invalid session offset');
        return ['arguments' => ['sessions', '--tool', $tool, '--offset', (string)$offset, '--json'], 'stdin' => ''];
    }
    if (in_array($action, ['restore-version', 'rollback', 'accept-version'], true)) {
        if (($request['confirm'] ?? null) !== true || !$validVersion($request['version'] ?? null)) {
            throw new InvalidArgumentException('Confirm the configured release');
        }
        return ['arguments' => ['__internal', $action, '--tool', $tool, '--version', $request['version'], '--confirm'], 'stdin' => ''];
    }
    if ($action === 'usage') {
        return ['arguments' => ['__internal', 'usage', '--tool', $tool], 'stdin' => ''];
    }
    if ($action === 'cleanup') {
        $kind = $request['kind'] ?? null;
        $identifier = $request['identifier'] ?? null;
        $pattern = $kind === 'legacy' ? '~\Apolicy-[A-Za-z0-9_-]+\.json\z~' : '~\Ageneration-[A-Za-z0-9-]+\z~';
        if (($request['confirm'] ?? false) !== true || !in_array($kind, ['previous', 'package', 'legacy'], true) ||
            !is_string($identifier) || strlen($identifier) > 100 || !preg_match($pattern, $identifier)) {
            throw new InvalidArgumentException('Confirm a single storage item');
        }
        return ['arguments' => ['__internal', 'cleanup', '--tool', $tool, '--kind', $kind, '--identifier', $identifier, '--confirm'], 'stdin' => ''];
    }
    if ($action === 'storage') {
        $destination = $request['destination'] ?? null;
        $choice = $request['choice'] ?? null;
        if (!is_string($destination) || strlen($destination) > 512 ||
            !preg_match('~\A/mnt/[A-Za-z0-9_-][A-Za-z0-9_.-]*(?:/[A-Za-z0-9_-][A-Za-z0-9_. -]*){2,}\z~', $destination) ||
            !in_array($choice, ['move', 'keep-live', 'restore-destination'], true)) {
            throw new InvalidArgumentException('Invalid storage request');
        }
        return ['arguments' => ['__internal', 'storage', '--tool', $tool, '--destination', $destination, '--choice', $choice], 'stdin' => ''];
    }
    if ($action === 'initialize') {
        $arguments = ['__internal', 'initialize', '--tool', $tool];
        if (($request['host_execution_opt_in'] ?? false) === true) {
            if ($tool !== 'codex') {
                throw new InvalidArgumentException('Host execution consent applies to Codex');
            }
            $arguments[] = '--host-execution-opt-in';
        }
    } else {
        $arguments = [$action, '--tool', $tool, '--json'];
    }
    return ['arguments' => $arguments, 'stdin' => ''];
}
