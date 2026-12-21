use std::{path::Path, process::Command};
#[test]
fn plugin_template_and_icon_are_valid_xml_with_bounded_hooks() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let result = Command::new("python3")
        .args([
            "-c",
            r#"
import pathlib,xml.etree.ElementTree as E
root=E.parse('packaging/ai-cli-manager.plg.in').getroot()
assert root.attrib['version']=='@PLUGIN_VERSION@'
assert root.tag=='PLUGIN' and root.attrib['name']=='ai-cli-manager'
import subprocess
files=root.findall('FILE')
assert root.attrib['min']=='7.3.4' and root.attrib['max'].startswith('7.')
for f in files:
    if f.find('INLINE') is not None:
        subprocess.run(['bash','-n'],input=f.findtext('INLINE'),text=True,check=True)
package=next(f for f in files if f.find('SHA256') is not None)
assert package.attrib['Min']=='7.3.4' and package.attrib['Max'].startswith('7.')
assert package.findtext('SHA256')=='@SHA256@'
assert 'Run' not in package.attrib
assert '__internal' not in files[0].findtext('INLINE')
installer=files[files.index(package)+1].findtext('INLINE')
assert installer.index('sha256sum --check') < installer.index('__internal upgrade') < installer.index('upgradepkg --install-new')
assert package.attrib['Name'] in installer
assert 'releases/download/v@VERSION@' in package.findtext('URL')
assert E.parse('assets/ai-cli-manager.svg').getroot().tag.endswith('svg')
for name in ['disks_mounted','stopping','stopping_svcs']:
    text=pathlib.Path('unraid/event',name).read_text()
    assert 'exec /usr/local/sbin/ai-cli-manager __internal' in text
    assert 'curl' not in text
"#,
        ])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
#[test]
#[ignore = "requires packaging/build.sh to produce static release artifacts"]
fn archive_has_only_manager_files_and_checksum_matches_manifest() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let result=Command::new("python3").args(["-c",r#"
import hashlib,json,pathlib,subprocess,tarfile,tempfile,os,xml.etree.ElementTree as E
root=E.parse('dist/ai-cli-manager.plg').getroot()
provenance=json.loads(pathlib.Path('dist/provenance.json').read_bytes())
version=provenance['version']
assert root.attrib['version']==provenance['plugin_version']=='.'.join(f'{int(n):04d}' for n in version.split('.'))
entry=next(f for f in root.findall('FILE') if f.find('SHA256') is not None)
name=pathlib.Path(entry.attrib['Name']).name
assert name==f'ai-cli-manager-{version}-x86_64-1.txz'
archive=pathlib.Path('dist',name)
assert hashlib.sha256(archive.read_bytes()).hexdigest()==entry.findtext('SHA256')
with tempfile.TemporaryDirectory(prefix="manager-installer-",dir="/tmp") as temporary:
    directory=pathlib.Path(temporary)
    script=root.findall("FILE")[2].findtext("INLINE")
    script=script.replace(entry.attrib["Name"],str(directory/"archive")).replace("/usr/local/sbin/ai-cli-manager",str(directory/"manager"))
    script=script.replace("upgradepkg --install-new",str(directory/"install")+" --install-new")
    assert "/boot/" not in script and "/usr/local/sbin/ai-cli-manager" not in script and "upgradepkg" not in script
    for executable in ["manager","install"]:
        path=directory/executable
        path.write_text('#!/bin/bash\necho "$*" >> events\nif [[ $1 == --install-new ]]; then exit "$INSTALL_STATUS"; fi\n')
        path.chmod(0o700)
    def run_install(code):
        return subprocess.run(["bash"],input=script,cwd=directory,env={"INSTALL_STATUS":str(code)},text=True,capture_output=True)
    events=directory/"events"
    (directory/"archive").write_bytes(b"damaged")
    assert run_install(0).returncode!=0 and not events.exists()
    (directory/"archive").write_bytes(archive.read_bytes())
    for code in [1,0]:
        events.write_text("")
        result=run_install(code)
        assert result.returncode==code, result.stderr
        assert events.read_text().splitlines()==["__internal upgrade","--install-new "+str(directory/"archive"),"__internal resume"]
with tarfile.open(archive) as package:
    page=package.extractfile('./usr/local/emhttp/plugins/ai-cli-manager/CommandLineTools.page').read().decode()
    header,body=page.split('\n---\n',1)
    assert 'Title="AI Agent Manager"' in header.splitlines()
    assert [line for line in header.splitlines() if line.startswith('Menu=')]==['Menu="Utilities"']
    assert root.attrib["launch"]=="Settings/CommandLineTools" and 'id="ai-cli-manager"' in body
    assert f'src="/plugins/ai-cli-manager/scripts/settings.js?v={version}"' in body
    assert '<details data-technical>' in body and 'data-action="initialize" hidden' in body
    assert package.getmember('./usr/local/emhttp/plugins/ai-cli-manager/scripts/settings.js').size > 0
    members=package.getmembers()
    assert len({m.mtime for m in members})==1
    assert all(m.mode == (0o755 if m.isdir() or m.mode & 0o111 else 0o644) for m in members)
    assert all(m.uid==0 and m.gid==0 and not m.issym() and not m.islnk() for m in members)
    paths={m.name.removeprefix('./') for m in members}
    for required in ['usr/local/sbin/ai-cli-manager','usr/local/emhttp/plugins/ai-cli-manager/include/actions.php','usr/local/emhttp/plugins/dynamix.plugin.manager/post-hooks/ai-cli-manager','install/slack-desc']:
        assert required in paths, required
    assert not any(p.startswith(('root/','mnt/','boot/')) for p in paths)
    assert package.getmember('.').mode == 0o755
    assert 'usr/share/doc/ai-cli-manager/licenses/THIRD-PARTY-NOTICES.txt' in paths
    assert any('SQLite-public-domain.txt' in p for p in paths)
    binary=package.extractfile('./usr/local/sbin/ai-cli-manager').read()
with tempfile.TemporaryDirectory(prefix='ai-cli-package-',dir='/tmp') as directory:
    path=pathlib.Path(directory,'manager');path.write_bytes(binary);path.chmod(0o700)
    assert 'INTERP' not in subprocess.check_output(['readelf','-l',path],text=True)
    assert 'NEEDED' not in subprocess.check_output(['readelf','-d',path],text=True)
    pathlib.Path(directory,'.ai-cli-manager-fixture').write_text('ai-cli-manager-fixture-v1\n')
    result=subprocess.run([path,'status','--json'],env={**os.environ,'AI_CLI_MANAGER_TEST_ROOT':directory},capture_output=True,text=True)
    assert result.returncode!=0 and json.loads(result.stderr)['code']=='fixture_override_forbidden'
"#]).current_dir(root).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
