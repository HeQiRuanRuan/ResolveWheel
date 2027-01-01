"""Local loopback GET benchmark, never requests state or saves any configuration."""
from http.client import HTTPConnection
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit


def bench(exe):
    with tempfile.TemporaryDirectory() as tmp:
        proc = subprocess.Popen(
            [str(exe), "--settings-test"], stdout=subprocess.PIPE,
            env=dict(os.environ, LOCALAPPDATA=tmp, APPDATA=tmp),
            creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            url = urlsplit(proc.stdout.readline().decode().strip())
            assert url.hostname == '127.0.0.1'
            samples = []
            for _ in range(105):
                start = time.perf_counter_ns()
                client = HTTPConnection(url.hostname, url.port, timeout=5)
                client.request("GET", url.path)
                response = client.getresponse()
                html = response.read()
                client.close()
                samples.append((time.perf_counter_ns() - start) / 1e6)
                assert response.status == 200 and len(html) > 90000
            data = sorted(samples[5:])
            print(exe, 'HTML n=100 ms', 'mean', round(statistics.mean(data), 4),
                  'median', round(statistics.median(data), 4), 'p95', data[94])
        finally:
            proc.terminate()
            proc.wait(timeout=5)


if __name__ == '__main__':
    for name in sys.argv[1:]:
        bench(Path(name).resolve())
