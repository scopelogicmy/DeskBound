import json
import os
import sys
import tempfile
import time
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS))

import measure_combined


def fake_table(rows):
    return measure_combined.fake_table(rows)


def clocked(seconds, interval, tables):
    clock = [0.0]
    sequence = iter(tables)

    def monotonic():
        return clock[0]

    def sleep(duration):
        clock[0] += duration

    window = measure_combined.sample_window(
        10,
        20,
        seconds,
        interval,
        read_table=lambda: next(sequence, tables[-1]),
        monotonic=monotonic,
        sleep=sleep,
    )
    return window, clock[0]


class PairedAccountingTests(unittest.TestCase):
    def test_peak_sums_each_paired_sample_instead_of_individual_peaks(self):
        tables = [
            fake_table(
                [
                    (10, 1, 150_000_000, "deskbound-desktop"),
                    (20, 1, 10_000_000, "deskbound-service"),
                ]
            ),
            fake_table(
                [
                    (10, 1, 10_000_000, "deskbound-desktop"),
                    (20, 1, 150_000_000, "deskbound-service"),
                ]
            ),
            fake_table(
                [
                    (10, 1, 10_000_000, "deskbound-desktop"),
                    (20, 1, 10_000_000, "deskbound-service"),
                ]
            ),
        ]
        sequence = iter([tables[0], *tables])
        clock = [0.0]

        def monotonic():
            return clock[0]

        def sleep(duration):
            clock[0] += duration

        report = measure_combined.measure_pids(
            10,
            20,
            2.0,
            1.0,
            read_table=lambda: next(sequence, tables[-1]),
            monotonic=monotonic,
            sleep=sleep,
        )
        self.assertEqual(report["combined_peak_bytes"], 160_000_000)
        self.assertEqual(report["individual_peak_bytes"]["desktop_resident_bytes"], 150_000_000)
        self.assertEqual(report["individual_peak_bytes"]["service_resident_bytes"], 150_000_000)
        self.assertEqual(report["sum_of_individual_peaks_bytes"], 300_000_000)
        self.assertLess(
            report["combined_peak_bytes"], report["sum_of_individual_peaks_bytes"]
        )
        self.assertTrue(report["result"]["passed"])
        self.assertEqual(
            [sample["combined_resident_bytes"] for sample in report["samples"]],
            [160_000_000, 160_000_000, 20_000_000],
        )

    def test_over_budget_combined_sample_fails(self):
        table = fake_table(
            [
                (10, 1, 120_000_000, "deskbound-desktop"),
                (20, 1, 120_000_000, "deskbound-service"),
            ]
        )
        clock = [0.0]
        report = measure_combined.measure_pids(
            10,
            20,
            1.0,
            1.0,
            read_table=lambda: table,
            monotonic=lambda: clock[0],
            sleep=lambda duration: clock.__setitem__(0, clock[0] + duration),
        )
        self.assertFalse(report["result"]["passed"])
        self.assertGreater(report["combined_peak_bytes"], measure_combined.MEMORY_LIMIT_BYTES)
        self.assertEqual(measure_combined.report_exit_code(report), 1)

    def test_missing_app_process_is_rejected(self):
        without_service = fake_table([(10, 1, 10_000_000, "deskbound-desktop")])
        with self.assertRaises(measure_combined.MissingProcessError):
            measure_combined.measure_pids(
                10,
                20,
                1.0,
                1.0,
                read_table=lambda: without_service,
            )

    def test_transient_gap_fails_the_report(self):
        first = fake_table(
            [
                (10, 1, 10_000_000, "deskbound-desktop"),
                (20, 1, 10_000_000, "deskbound-service"),
            ]
        )
        gap = fake_table([(10, 1, 10_000_000, "deskbound-desktop")])
        tables = [first, first, gap, first, first]
        sequence = iter(tables)
        clock = [0.0]
        report = measure_combined.measure_pids(
            10,
            20,
            3.0,
            1.0,
            read_table=lambda: next(sequence, first),
            monotonic=lambda: clock[0],
            sleep=lambda duration: clock.__setitem__(0, clock[0] + duration),
        )
        self.assertFalse(report["result"]["passed"])
        self.assertEqual(len(report["attribution_gaps"]), 1)
        self.assertEqual(report["attribution_gaps"][0]["missing"], ["service"])


class ExternalWorkloadTests(unittest.TestCase):
    def test_provider_child_is_reported_separately(self):
        table = fake_table(
            [
                (10, 1, 100_000_000, "deskbound-desktop"),
                (20, 1, 40_000_000, "deskbound-service"),
                (30, 10, 500_000_000, "codex native tool"),
            ]
        )
        clock = [0.0]
        report = measure_combined.measure_pids(
            10,
            20,
            1.0,
            1.0,
            read_table=lambda: table,
            monotonic=lambda: clock[0],
            sleep=lambda duration: clock.__setitem__(0, clock[0] + duration),
        )
        self.assertEqual(report["combined_peak_bytes"], 140_000_000)
        self.assertTrue(report["result"]["passed"])
        self.assertEqual(report["external_peak_sampled_bytes"], 500_000_000)
        self.assertEqual(len(report["external_processes"]), 1)
        external = report["external_processes"][0]
        self.assertEqual(external["pid"], 30)
        self.assertEqual(external["role"], "desktop_descendant")
        self.assertEqual(external["peak_resident_bytes"], 500_000_000)
        self.assertEqual(report["gpu"]["subtracted_bytes"], 0)
        self.assertIsNone(report["gpu"]["attributed_bytes"])

    def test_data_directory_named_process_outside_tree_is_a_gap(self):
        directory = Path("/private/deskbound-data")
        table = fake_table(
            [
                (10, 1, 10_000_000, "deskbound-desktop"),
                (20, 1, 10_000_000, "deskbound-service --data-dir /private/deskbound-data"),
                (40, 1, 90_000_000, "reparented tool --data-dir /private/deskbound-data"),
            ]
        )
        clock = [0.0]
        report = measure_combined.measure_pids(
            10,
            20,
            1.0,
            1.0,
            read_table=lambda: table,
            monotonic=lambda: clock[0],
            sleep=lambda duration: clock.__setitem__(0, clock[0] + duration),
            data_directory=directory,
        )
        self.assertEqual(report["combined_peak_bytes"], 20_000_000)
        self.assertFalse(report["result"]["passed"])
        outside = [
            gap
            for gap in report["attribution_gaps"]
            if gap.get("process", {}).get("pid") == 40
        ]
        self.assertEqual(len(outside), 1)
        self.assertIn("outside both app process trees", outside[0]["attribution"])

    def test_shell_ancestors_naming_the_data_directory_are_not_attributed(self):
        directory = "/private/deskbound-data"
        parent = 4000
        table = fake_table(
            [
                (10, 1, 10_000_000, "deskbound-desktop"),
                (20, 1, 10_000_000, f"deskbound-service --data-dir {directory}"),
                (os.getpid(), parent, 20_000_000, "measure_combined.py"),
                (parent, 1, 30_000_000, f"zsh -c measure --data-dir {directory}"),
            ]
        )
        self.assertEqual(
            measure_combined.external_outside_tree(
                table, {10, 20}, Path(directory)
            ),
            [],
        )


class WindowTests(unittest.TestCase):
    def test_soak_duration_runs_on_injected_clock_without_real_sleeps(self):
        table = fake_table(
            [
                (10, 1, 10_000_000, "deskbound-desktop"),
                (20, 1, 10_000_000, "deskbound-service"),
            ]
        )
        started = time.monotonic()
        window, elapsed = clocked(1800.0, 1.0, [table])
        self.assertLess(time.monotonic() - started, 1.0)
        self.assertEqual(window["sampled_seconds"], 1800.0)
        self.assertEqual(len(window["samples"]), 1801)
        self.assertEqual(elapsed, 1800.0)
        self.assertEqual(window["gaps"], [])

    def test_sampling_overhead_does_not_extend_the_window(self):
        table = fake_table(
            [
                (10, 1, 10_000_000, "deskbound-desktop"),
                (20, 1, 10_000_000, "deskbound-service"),
            ]
        )
        clock = [0.0]

        def monotonic():
            return clock[0]

        def sleep(duration):
            clock[0] += duration

        def read_table():
            clock[0] += 0.1
            return table

        window = measure_combined.sample_window(
            10,
            20,
            10.0,
            1.0,
            read_table=read_table,
            monotonic=monotonic,
            sleep=sleep,
        )
        self.assertLessEqual(clock[0], 10.2)
        self.assertGreaterEqual(window["sampled_seconds"], 9.0)
        self.assertEqual(len(window["samples"]), 11)

    def test_sampling_bounds_are_enforced(self):
        with self.assertRaises(ValueError):
            measure_combined.sample_window(1, 2, 0.5, 0.1)
        with self.assertRaises(ValueError):
            measure_combined.sample_window(1, 2, 1.0, 0.01)

    def test_full_window_completes_and_an_empty_table_is_missing(self):
        table = fake_table(
            [
                (10, 1, 10_000_000, "deskbound-desktop"),
                (20, 1, 10_000_000, "deskbound-service"),
            ]
        )
        window, elapsed = clocked(30.0, 1.0, [table])
        self.assertEqual(window["sampled_seconds"], 30.0)
        self.assertEqual(len(window["samples"]), 31)
        self.assertEqual(elapsed, 30.0)
        with self.assertRaises(measure_combined.MissingProcessError):
            measure_combined.measure_pids(
                10,
                20,
                2.0,
                1.0,
                read_table=lambda: fake_table([]),
            )


class LaunchAccountingTests(unittest.TestCase):
    def test_desktop_arguments_bound_the_workload_and_forward_modes(self):
        arguments = measure_combined.desktop_launch_arguments(
            Path("/tmp/deskbound-desktop"),
            "http://127.0.0.1:4379",
            15.4,
            idle=True,
            list_only=True,
        )
        self.assertEqual(arguments[0], "/tmp/deskbound-desktop")
        self.assertIn("--service-url", arguments)
        self.assertEqual(arguments[arguments.index("--service-url") + 1], "http://127.0.0.1:4379")
        self.assertEqual(arguments[arguments.index("--benchmark-seconds") + 1], "21")
        self.assertIn("--idle", arguments)
        self.assertIn("--list-only", arguments)

    def test_fresh_data_directory_rejects_existing_content(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "data"
            measure_combined.prepare_data_directory(path, reuse=False)
            self.assertTrue(path.is_dir())
            self.assertEqual(path.stat().st_mode & 0o777, 0o700)
            (path / "token").write_text("existing")
            with self.assertRaises(measure_combined.MeasureError):
                measure_combined.prepare_data_directory(path, reuse=False)
            measure_combined.prepare_data_directory(path, reuse=True)

    def test_launch_record_names_only_the_owned_service(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "launch.json"
            path.write_text(
                json.dumps(
                    {
                        "instance_id": "instance",
                        "endpoint": "http://127.0.0.1:4379",
                        "service_pid": 4242,
                        "data_dir": directory,
                        "started_at_unix_seconds": 1,
                    }
                )
            )
            matches = measure_combined.wait_for_launch_record(
                path, 4242, time.monotonic() + 0.5
            )
            self.assertEqual(matches["service_pid"], 4242)
            self.assertNotIn("desktop_pid", matches)
            self.assertIsNone(
                measure_combined.wait_for_launch_record(
                    path, 4343, time.monotonic() + 0.2
                )
            )

    def test_attach_rejects_measuring_itself(self):
        with self.assertRaises(measure_combined.MeasureError):
            measure_combined.measure_pids(
                os.getpid(),
                999_999,
                1.0,
                1.0,
                read_table=lambda: fake_table(
                    [
                        (
                            os.getpid(),
                            1,
                            10_000_000,
                            "measure",
                        )
                    ]
                ),
            )


class RealConsumerTests(unittest.TestCase):
    def test_two_controlled_processes_are_accounted_and_pass(self):
        with measure_combined.ResidentConsumer(16_000_000) as desktop:
            with measure_combined.ResidentConsumer(16_000_000) as service:
                report = measure_combined.measure_pids(
                    desktop.process.pid,
                    service.process.pid,
                    1.0,
                    0.2,
                )
        self.assertTrue(report["result"]["passed"], report["result"]["reasons"])
        self.assertGreaterEqual(report["combined_peak_bytes"], 25_000_000)
        self.assertLess(report["combined_peak_bytes"], measure_combined.MEMORY_LIMIT_BYTES)
        self.assertGreaterEqual(report["sample_count"], 2)
        self.assertEqual(report["external_processes"], [])
        self.assertEqual(report["processes"]["desktop"]["pid"], desktop.process.pid)

    def test_intentional_over_budget_processes_fail_without_a_gui(self):
        with measure_combined.ResidentConsumer(115_000_000) as desktop:
            with measure_combined.ResidentConsumer(115_000_000) as service:
                report = measure_combined.measure_pids(
                    desktop.process.pid,
                    service.process.pid,
                    1.0,
                    0.2,
                )
        self.assertFalse(report["result"]["passed"])
        self.assertGreater(report["combined_peak_bytes"], measure_combined.MEMORY_LIMIT_BYTES)
        self.assertIn(
            "exceeds",
            " ".join(report["result"]["reasons"]),
        )
        self.assertEqual(measure_combined.report_exit_code(report), 1)


if __name__ == "__main__":
    unittest.main(verbosity=2)
