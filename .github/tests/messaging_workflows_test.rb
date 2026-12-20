# Run locally with Ruby, Bash and PowerShell 7.
# ruby .github/tests/messaging_workflows_test.rb
require 'minitest/autorun'
require 'json'
require 'open3'
require 'tmpdir'
require 'yaml'

class MessagingWorkflowsTest < Minitest::Test
  def workflows
    @workflows ||= Dir[File.join(__dir__, '../workflows/messaging-*.yml')].to_h do |path|
      [File.basename(path, '.yml'), YAML.safe_load(File.read(path))]
    end
  end

  def step(platform, job, name)
    steps = workflows.fetch("messaging-#{platform}").fetch('jobs').fetch(job).fetch('steps')
    steps.find { |s| s['name'] == name }.fetch('run')
  end

  def test_action_revisions_and_permissions
    workflows.each do |file, workflow|
      assert_equal({ 'contents' => 'read' }, workflow.fetch('permissions'), file)
      workflow.fetch('jobs').each do |id, job|
        allowed = { 'contents' => 'read' }
        allowed['id-token'] = 'write' if file == 'messaging-windows' && id == 'installer'
        assert_equal allowed, job.fetch('permissions', workflow['permissions']), "#{file}/#{id}"
        job.fetch('steps').each do |s|
          refute_match /\$\{\{\s*(?:inputs|secrets|github\.event)\b/, s['run'], file if s['run']
          action = s['uses']
          next unless action
          next if action == '$/.github/actions/uplink-rust'
          assert_match %r{\A[^@\s]+@[0-9a-f]{40}\z}, action, file
          if action.start_with?('actions/checkout@')
            assert_equal false, s.dig('with', 'persist-credentials'), file
          end
        end
      end
    end
  end

  def linux_version(version, build, manifest = nil)
    Dir.mktmpdir do |dir|
      file = File.join(dir, 'env')
      File.write(File.join(dir, 'pubspec.yaml'), manifest) if manifest
      env = { 'VERSION' => version, 'BUILD' => build, 'GITHUB_ENV' => file,
              'GITHUB_EVENT_NAME' => manifest ? 'push' : 'workflow_dispatch' }
      script = step('linux', 'package', 'Validate release inputs')
      _, err, status = Open3.capture3(env, 'bash', '-c', script, chdir: dir)
      if status.success?
        File.read(file)
      else
        assert_includes err, 'Expected a three-part version'
        refute File.exist?(file), 'Invalid inputs must never reach GITHUB_ENV'
        nil
      end
    end
  end

  def windows_version(version, build)
    env = { 'APP_VERSION' => version, 'APP_BUILD' => build }
    script = step('windows', 'installer', 'Validate release inputs')
    _, err, status = Open3.capture3(env, 'pwsh', '-NoProfile', '-NonInteractive', '-Command', script)
    assert_includes err, 'Expected a three-part version' unless status.success?
    status.success?
  end

  def test_dispatch_versions
    assert_equal "VERSION=0.15.13\nBUILD=330\n", linux_version('0.15.13', '330')
    assert windows_version('0.15.13', '330')
    [['', '330'], ['0.15', '330'], ["0.15.13\n", '330'], ['0.15.13', "330\nOTHER=1"],
     ['0.15.13', '330 extra'], ['0.15.13', ''], ['0.15.13', '-1']].each do |version, build|
      assert_nil linux_version(version, build)
      refute windows_version(version, build)
    end
  end

  def test_linux_tag_uses_one_complete_manifest_version
    line = "version: 0.15.13+330\n"
    assert_equal "VERSION=0.15.13\nBUILD=330\n", linux_version('', '', "name: uplink\n#{line}")
    assert_nil linux_version('', '', 'version: 0.15.13')
    assert_nil linux_version('', '', line * 2)
  end

  def test_build_arguments_remain_separate_and_literal
    # Stand in for Flutter so no build runs and no signing credentials are used.
    env = { 'KLIPY_APP_KEY' => 'test & spaces', 'POSTHOG_KEY' => 'literal $value',
            'WALLETCONNECT_PROJECT_ID' => 'id=42' }
    defines = env.map { |key, value| "--dart-define=#{key}=#{value}" }
    linux = step('linux', 'package', 'Build the app')
    windows = step('windows', 'installer', 'Build the app')
    args = %w[--release --build-name=0.15.13 --build-number=330 --dart-define=GHOST_BUILD=330 --dart-define=GHOST_VERSION=0.15.13]

    shell = "flutter() { printf '%s\\n' \"$@\"; }\n"
    out, err, status = Open3.capture3(env.merge('VERSION' => '0.15.13', 'BUILD' => '330'),
                                      'bash', '-c', shell + linux)
    assert status.success?, err
    assert_equal %w[build linux] + args + defines, out.lines.map(&:chomp)

    shell = "function flutter { ConvertTo-Json -InputObject $args -Compress }\n"
    out, err, status = Open3.capture3(env.merge('APP_VERSION' => '0.15.13', 'APP_BUILD' => '330'),
                                      'pwsh', '-NoProfile', '-NonInteractive', '-Command', shell + windows)
    assert status.success?, err
    assert_equal %w[build windows] + args + defines, JSON.parse(out)
  end

  def test_installer_receives_the_same_version_and_signing_switches
    command = step('windows', 'installer', 'Build the installer').lines.find { |line| line.start_with?('iscc ') }
    refute_nil command
    shell = "function iscc { ConvertTo-Json -InputObject $args -Compress }\n$sign = @('/DSign', '/Sghost=test signer')\n"
    out, err, status = Open3.capture3({ 'APP_VERSION' => '0.15.13' },
                                      'pwsh', '-NoProfile', '-NonInteractive', '-Command', shell + command)
    assert status.success?, err
    assert_equal ['/DAppVersion=0.15.13', '/DSource=build\windows\x64\runner\Release',
                  '/DSign', '/Sghost=test signer', 'windows\installer.iss'], JSON.parse(out)
  end
end
