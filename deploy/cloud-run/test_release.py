"""Exercise traffic promotion and rollback without contacting Google Cloud."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.env = os.environ | {
            "PATH": f"{self.root}:{os.environ['PATH']}",
            "TEST_ROOT": str(self.root),
            "GCP_PROJECT": "test-project",
            "GCP_REGION": "us-east4",
            "GCP_CLOUD_RUN_SERVICE": "studio",
            "GCP_RUNTIME_SERVICE_ACCOUNT": "runtime@test-project.iam.gserviceaccount.com",
            "GCP_CLOUD_SQL_INSTANCE": "test-project:us-east4:studio",
            "RELEASE_SHA": "a" * 40,
            "RELEASE_IMAGE": "registry/studio@sha256:" + "b" * 64,
            "GITHUB_RUN_ID": "123",
            "GITHUB_RUN_ATTEMPT": "1",
        }
        self.executable("gcloud", '''
import json, os, pathlib, sys
root = pathlib.Path(os.environ["TEST_ROOT"])
args = sys.argv[1:]
with (root / "calls").open("a") as output:
    output.write(json.dumps(args) + "\\n")
if args[:3] == ["run", "services", "describe"]:
    if "--format=value(status.latestCreatedRevisionName)" in args:
        print("studio-generated-revision")
    elif "--format=value(status.url)" in args:
        print("https://service.test")
    else:
        print(json.dumps({"status": {"traffic": [
            {"revisionName": "studio-old", "percent": 100},
            {"tag": "candidate", "url": "https://candidate.test"}
        ]}}))
''')
        self.executable("curl", '''
import os, sys
failure = os.environ.get("FAIL_PROBE", "")
if failure and any(failure in arg for arg in sys.argv):
    sys.exit(22)
''')

    def executable(self, name, body):
        import sys

        file = self.root / name
        file.write_text(f"#!{sys.executable}\n{body}")
        file.chmod(0o755)

    def release(self, *arguments):
        return subprocess.run(
            ["bash", str(Path(__file__).with_name("release.sh")), *arguments],
            env=self.env, capture_output=True, text=True, check=False,
        )

    def traffic_changes(self):
        return [
            argument
            for line in (self.root / "calls").read_text().splitlines()
            for argument in json.loads(line)
            if argument.startswith("--to-revisions=")
        ]

    def test_candidate_failure_never_moves_traffic(self):
        self.env["FAIL_PROBE"] = "candidate.test"
        self.assertNotEqual(self.release().returncode, 0)
        self.assertEqual(self.traffic_changes(), [])

    def test_service_failure_restores_previous_revision(self):
        self.env["FAIL_PROBE"] = "service.test"
        self.assertNotEqual(self.release().returncode, 0)
        self.assertEqual(self.traffic_changes(), [
            "--to-revisions=studio-generated-revision=100",
            "--to-revisions=studio-old=100",
        ])

    def test_success_promotes_exact_revision(self):
        result = self.release()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.traffic_changes(), ["--to-revisions=studio-generated-revision=100"])
        self.assertIn("--no-traffic", (self.root / "calls").read_text())

    def test_bootstrap_is_refused(self):
        self.assertNotEqual(self.release("bootstrap").returncode, 0)
        self.assertFalse((self.root / "calls").exists())

    def test_release_preserves_terraform_owned_configuration(self):
        result = self.release()
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = [json.loads(line) for line in (self.root / "calls").read_text().splitlines()]
        updates = [call for call in calls if call[:3] == ["run", "services", "update"]]
        self.assertEqual(len(updates), 1)
        self.assertEqual(updates[0][4:], [
            "--project=test-project", "--region=us-east4", "--quiet",
            "--image=" + self.env["RELEASE_IMAGE"], "--no-traffic",
            "--update-labels=release-sha=" + self.env["RELEASE_SHA"],
        ])
        self.assertTrue(any("--set-tags=candidate=studio-generated-revision" in call for call in calls))

    def test_mutable_image_tag_is_refused(self):
        self.env["RELEASE_IMAGE"] = "registry/studio:latest"
        self.assertNotEqual(self.release().returncode, 0)
        self.assertFalse((self.root / "calls").exists())


if __name__ == "__main__":
    unittest.main()
