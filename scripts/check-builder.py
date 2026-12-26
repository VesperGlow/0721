#!/usr/bin/env python3
"""Exercise separate site/theme paths and transactional search indexing via the CLI."""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def check(binary):
    repo = Path(__file__).resolve().parents[1]
    binary = Path(binary).resolve()
    with tempfile.TemporaryDirectory(prefix='lilium-cli-') as directory:
        root = Path(directory)
        site = root / 'my blog'
        site.mkdir()
        shutil.copy(repo / 'fixture/site.toml', site / 'site.toml')
        post = site / 'content/posts/example'
        post.mkdir(parents=True)
        post_file = post / 'index.md'
        post_file.write_text('---\ntitle: 示例\ndate: 2026-01-01\n---\n\n第一版正文。\n')
        static = site / 'static'
        static.mkdir()
        (static / 'custom.txt').write_text('site-specific asset')
        commands = root / 'bin'
        commands.mkdir()
        pagefind = commands / 'pagefind'
        pagefind.write_text('#!/bin/sh\nexit 42\n')
        pagefind.chmod(0o755)
        env = dict(os.environ, PATH=str(commands) + os.pathsep + os.environ['PATH'])
        # Exercise the actual container command without requiring a container runtime.
        (commands / 'ssg').symlink_to(binary)
        env.update(LILIUM_HOME=str(site), LILIUM_THEME=str(repo / 'theme'))
        command = [str(binary), 'build', '--source', str(site), '--theme', str(repo / 'theme')]

        def run(args, success=True):
            result = subprocess.run(args, cwd=root, env=env, text=True, capture_output=True)
            if (result.returncode == 0) != success:
                raise AssertionError(result.stdout + result.stderr)
            return result

        run(command)
        output = site / 'public'
        original = (output / 'posts/example/index.html').read_text()
        assert '第一版正文' in original
        assert (output / 'custom.txt').read_text() == 'site-specific asset'
        assert not (site / 'theme').exists()
        (output / 'obsolete.txt').write_text('old artifact')
        post_file.write_text(post_file.read_text().replace('第一版', '第二版'))

        # Search failure and a missing search executable must both retain old output.
        result = run(['sh', str(repo / 'deploy/container-build.sh')], success=False)
        assert 'Pagefind 构建失败' in result.stderr
        assert (output / 'posts/example/index.html').read_text() == original
        assert (output / 'obsolete.txt').exists()
        pagefind.unlink()
        missing_env_path = env['PATH']
        env['PATH'] = str(commands)
        try:
            result = run(command + ['--pagefind'], success=False)
        finally:
            env['PATH'] = missing_env_path
        assert '运行 Pagefind 失败' in result.stderr
        assert (output / 'posts/example/index.html').read_text() == original

        # A successful index is written to staging, then published alongside new HTML.
        pagefind.write_text('#!/bin/sh\nset -eu\nmkdir -p "$2/pagefind"\nprintf indexed > "$2/pagefind/test.txt"\n')
        pagefind.chmod(0o755)
        run(['sh', str(repo / 'deploy/container-build.sh')])
        assert '第二版正文' in (output / 'posts/example/index.html').read_text()
        assert (output / 'pagefind/test.txt').read_text() == 'indexed'
        assert not (output / 'obsolete.txt').exists()
        assert not list(site.glob('.ssg-*'))
    print('Builder OK: separate site/theme, container command, search failures and publication')


if __name__ == '__main__':
    check(sys.argv[1])
