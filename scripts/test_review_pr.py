import argparse
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from scripts import review_pr


class ReviewPrTests(unittest.TestCase):
    def test_diff_is_bounded_and_marks_truncation(self):
        original_limit = review_pr.MAX_PATCH_CHARS
        review_pr.MAX_PATCH_CHARS = 30
        try:
            diff, truncated, names = review_pr.build_diff([
                {"filename": "one.py", "patch": "@@ -1 +1 @@\n-a\n+b"},
                {"filename": "two.py", "patch": "@@ -1 +1 @@\n-c\n+d"},
            ])
        finally:
            review_pr.MAX_PATCH_CHARS = original_limit
        self.assertTrue(truncated)
        self.assertLessEqual(len(diff), 30)
        self.assertEqual(names, ["one.py"])

    def test_malformed_model_shape_is_unavailable(self):
        with patch.object(review_pr, "request_json", return_value={"choices": []}):
            with self.assertRaises(review_pr.ReviewUnavailable):
                review_pr.call_model("https://api.openai.com/v1", "m", "secret", "diff")

    def test_incomplete_model_output_is_not_a_completed_review(self):
        with patch.object(review_pr, "request_json", return_value={"choices": [
                {"finish_reason": "length", "message": {"content": "partial finding"}}]}):
            with self.assertRaises(review_pr.ReviewUnavailable):
                review_pr.call_model("https://api.openai.com/v1", "m", "secret", "diff")

    def test_successful_review_records_head_and_detects_staleness(self):
        args = argparse.Namespace(number=12, repository="owner/repo", api_url="https://api.github.com")
        for after_sha in ("abc", "new-head"):
            with self.subTest(after_sha=after_sha), \
                    patch.dict(os.environ, {"OPENAI_API_KEY": "fixture-key", "GITHUB_TOKEN": "fixture-token"}), \
                    patch.object(review_pr, "request_json", side_effect=[
                        {"head": {"sha": "abc"}, "title": "Fix", "body": "Requirement"},
                        [{"filename": "app.py", "patch": "@@ -1 +1 @@\n-old\n+new"}],
                        {"choices": [{"finish_reason": "stop", "message": {"content": "Review findings"}}]},
                        {"head": {"sha": after_sha}},
                    ]):
                report = review_pr.run(args)
            self.assertEqual(report["status"], "completed")
            self.assertEqual(report["head_sha"], "abc")
            self.assertEqual(report["stale_head"], after_sha != "abc")
            self.assertEqual(report["files_reviewed"], ["app.py"])

    def test_http_error_is_unavailable(self):
        with patch.object(review_pr.urllib.request, "urlopen", side_effect=review_pr.urllib.error.HTTPError(
                "https://example.test", 429, "rate limit", {}, None)):
            with self.assertRaises(review_pr.ReviewUnavailable):
                review_pr.request_json("https://example.test", "token")

    def test_malformed_http_json_is_unavailable(self):
        class Response:
            def __enter__(self):
                return self

            def __exit__(self, *args):
                return False

            def read(self, limit):
                return b"not json"

        with patch.object(review_pr.urllib.request, "urlopen", return_value=Response()):
            with self.assertRaises(review_pr.ReviewUnavailable):
                review_pr.request_json("https://example.test", "token")

    def test_missing_key_reports_unavailable_without_network(self):
        args = argparse.Namespace(number=12, repository="owner/repo", api_url="https://api.github.com")
        with patch.dict(os.environ, {"OPENAI_API_KEY": ""}, clear=False), \
                patch.object(review_pr, "fetch_pr", side_effect=AssertionError("unexpected network")):
            report = review_pr.run(args)
        self.assertEqual(report["status"], "unavailable")
        self.assertIn("OPENAI_API_KEY", report["reason"])

    def test_writes_json_and_markdown_report(self):
        with tempfile.TemporaryDirectory() as tmp:
            report = {"status": "unavailable", "pull_request": 8, "head_sha": "abc",
                      "review": None, "stale_head": False, "reason": "key missing"}
            review_pr.write_outputs(Path(tmp), report)
            self.assertEqual(json.loads((Path(tmp) / "review.json").read_text()), report)
            self.assertIn("Advisory only", (Path(tmp) / "review.md").read_text())


if __name__ == "__main__":
    unittest.main()
