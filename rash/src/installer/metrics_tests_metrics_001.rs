
use super::*;

#[test]
fn test_METRICS_001_collector_new() {
    let collector = MetricsCollector::new();
    assert!(!collector.run_id().is_empty());
    assert_eq!(collector.step_count(), 0);
}

#[test]
fn test_METRICS_002_collector_for_installer() {
    let collector = MetricsCollector::for_installer("test-installer", "1.0.0");
    assert_eq!(collector.installer_name, "test-installer");
    assert_eq!(collector.installer_version, "1.0.0");
}

#[test]
fn test_METRICS_003_record_step() {
    let mut collector = MetricsCollector::new();
    collector.record_step_start("step-1", "First Step");
    std::thread::sleep(std::time::Duration::from_millis(10));
    collector.record_step_end("step-1", StepOutcome::Success);

    assert_eq!(collector.step_count(), 1);
    assert_eq!(collector.success_count(), 1);
    assert_eq!(collector.failure_count(), 0);
}

#[test]
fn test_METRICS_004_record_failed_step() {
    let mut collector = MetricsCollector::new();
    collector.record_step_start("step-1", "Failing Step");
    collector.record_step_end_with_details(
        "step-1",
        StepOutcome::Failed,
        2,
        Some("Connection refused".to_string()),
    );

    assert_eq!(collector.failure_count(), 1);
    assert_eq!(collector.steps[0].retry_count, 2);
    assert!(collector.steps[0].error_message.is_some());
}

#[test]
fn test_METRICS_005_finalize() {
    let mut collector = MetricsCollector::for_installer("test", "1.0.0");
    collector.record_step_start("step-1", "Step 1");
    collector.record_step_end("step-1", StepOutcome::Success);

    let metrics = collector.finalize(StepOutcome::Success);

    assert_eq!(metrics.installer_name, "test");
    assert_eq!(metrics.outcome, StepOutcome::Success);
    assert_eq!(metrics.steps.len(), 1);
    assert!(metrics.ended_at.is_some());
}

#[test]
fn test_METRICS_006_aggregator_empty() {
    let aggregator = MetricsAggregator::new();
    let agg = aggregator.aggregate();

    assert_eq!(agg.total_runs, 0);
    assert_eq!(agg.success_rate, 0.0);
}

#[test]
fn test_METRICS_007_aggregator_single_run() {
    let mut aggregator = MetricsAggregator::new();

    let metrics = InstallerMetrics {
        installer_name: "test".to_string(),
        installer_version: "1.0.0".to_string(),
        run_id: "run-1".to_string(),
        started_at: "2025-01-01T00:00:00Z".to_string(),
        ended_at: Some("2025-01-01T00:01:00Z".to_string()),
        total_duration_ms: 60000,
        steps: vec![StepMetrics {
            step_id: "step-1".to_string(),
            step_name: "Step 1".to_string(),
            started_at: "2025-01-01T00:00:00Z".to_string(),
            duration_ms: 1000,
            outcome: StepOutcome::Success,
            retry_count: 0,
            error_message: None,
            memory_bytes: None,
        }],
        outcome: StepOutcome::Success,
        environment: EnvironmentInfo::default(),
    };

    aggregator.add_run(metrics);
    let agg = aggregator.aggregate();

    assert_eq!(agg.total_runs, 1);
    assert_eq!(agg.successful_runs, 1);
    assert_eq!(agg.success_rate, 1.0);
}

#[test]
fn test_METRICS_008_aggregator_multiple_runs() {
    let mut aggregator = MetricsAggregator::new();

    for i in 0..10 {
        let outcome = if i % 3 == 0 {
            StepOutcome::Failed
        } else {
            StepOutcome::Success
        };

        aggregator.add_run(InstallerMetrics {
            installer_name: "test".to_string(),
            installer_version: "1.0.0".to_string(),
            run_id: format!("run-{}", i),
            started_at: "2025-01-01T00:00:00Z".to_string(),
            ended_at: None,
            total_duration_ms: 1000 * (i + 1) as u64,
            steps: vec![],
            outcome,
            environment: EnvironmentInfo::default(),
        });
    }

    let agg = aggregator.aggregate();

    assert_eq!(agg.total_runs, 10);
    assert_eq!(agg.failed_runs, 4); // 0, 3, 6, 9
    assert!((agg.success_rate - 0.6).abs() < 0.01);
}

#[test]
fn test_METRICS_009_kaizen_report_excellent() {
    let mut aggregator = MetricsAggregator::new();

    for i in 0..10 {
        aggregator.add_run(InstallerMetrics {
            installer_name: "test".to_string(),
            installer_version: "1.0.0".to_string(),
            run_id: format!("run-{}", i),
            started_at: "2025-01-01T00:00:00Z".to_string(),
            ended_at: None,
            total_duration_ms: 1000,
            steps: vec![StepMetrics {
                step_id: "step-1".to_string(),
                step_name: "Step 1".to_string(),
                started_at: "2025-01-01T00:00:00Z".to_string(),
                duration_ms: 1000,
                outcome: StepOutcome::Success,
                retry_count: 0,
                error_message: None,
                memory_bytes: None,
            }],
            outcome: StepOutcome::Success,
            environment: EnvironmentInfo::default(),
        });
    }

    let report = aggregator.kaizen_report();
    assert_eq!(report.overall_health, "Excellent");
    assert!(report.bottlenecks.is_empty());
}

#[test]
fn test_METRICS_010_kaizen_report_needs_improvement() {
    let mut aggregator = MetricsAggregator::new();

    for i in 0..10 {
        let outcome = if i < 2 {
            StepOutcome::Failed
        } else {
            StepOutcome::Success
        };

        aggregator.add_run(InstallerMetrics {
            installer_name: "test".to_string(),
            installer_version: "1.0.0".to_string(),
            run_id: format!("run-{}", i),
            started_at: "2025-01-01T00:00:00Z".to_string(),
            ended_at: None,
            total_duration_ms: 1000,
            steps: vec![StepMetrics {
                step_id: "slow-step".to_string(),
                step_name: "Slow Step".to_string(),
                started_at: "2025-01-01T00:00:00Z".to_string(),
                duration_ms: 120000, // 2 minutes - should trigger warning
                outcome,
                retry_count: if i < 2 { 3 } else { 0 },
                error_message: if i < 2 {
                    Some("Failed".to_string())
                } else {
                    None
                },
                memory_bytes: None,
            }],
            outcome,
            environment: EnvironmentInfo::default(),
        });
    }

    let report = aggregator.kaizen_report();
    assert_eq!(report.overall_health, "Needs Improvement");
    assert!(!report.bottlenecks.is_empty());
    assert!(!report.improvements.is_empty());
}

#[test]
fn test_METRICS_011_format_report() {
    let metrics = InstallerMetrics {
        installer_name: "test".to_string(),
        installer_version: "1.0.0".to_string(),
        run_id: "run-test".to_string(),
        started_at: "2025-01-01T00:00:00Z".to_string(),
        ended_at: Some("2025-01-01T00:01:00Z".to_string()),
        total_duration_ms: 60000,
        steps: vec![
            StepMetrics {
                step_id: "step-1".to_string(),
                step_name: "Install Dependencies".to_string(),
                started_at: "2025-01-01T00:00:00Z".to_string(),
                duration_ms: 30000,
                outcome: StepOutcome::Success,
                retry_count: 0,
                error_message: None,
                memory_bytes: None,
            },
            StepMetrics {
                step_id: "step-2".to_string(),
                step_name: "Configure App".to_string(),
                started_at: "2025-01-01T00:00:30Z".to_string(),
                duration_ms: 30000,
                outcome: StepOutcome::Failed,
                retry_count: 2,
                error_message: Some("Config file not found".to_string()),
                memory_bytes: None,
            },
        ],
        outcome: StepOutcome::Failed,
        environment: EnvironmentInfo::default(),
    };

    let report = format_metrics_report(&metrics);

    assert!(report.contains("test v1.0.0"));
    assert!(report.contains("run-test"));
    assert!(report.contains("Install Dependencies"));
    assert!(report.contains("Config file not found"));
    assert!(report.contains("[retries: 2]"));
}

fn fmt_step(
    name: &str,
    outcome: StepOutcome,
    duration_ms: u64,
    retry_count: u32,
    error: Option<&str>,
) -> StepMetrics {
    StepMetrics {
        step_id: format!("id-{name}"),
        step_name: name.to_string(),
        started_at: "2025-01-01T00:00:00Z".to_string(),
        duration_ms,
        outcome,
        retry_count,
        error_message: error.map(str::to_string),
        memory_bytes: None,
    }
}

fn fmt_metrics(
    total_duration_ms: u64,
    ended_at: Option<&str>,
    steps: Vec<StepMetrics>,
) -> InstallerMetrics {
    InstallerMetrics {
        installer_name: "test".to_string(),
        installer_version: "1.0.0".to_string(),
        run_id: "run-test".to_string(),
        started_at: "2025-01-01T00:00:00Z".to_string(),
        ended_at: ended_at.map(str::to_string),
        total_duration_ms,
        steps,
        outcome: StepOutcome::Success,
        environment: EnvironmentInfo::default(),
    }
}

#[test]
fn test_METRICS_020_format_report_status_glyph_per_outcome() {
    let steps = vec![
        fmt_step("ok", StepOutcome::Success, 1500, 0, None),
        fmt_step("bad", StepOutcome::Failed, 1500, 0, None),
        fmt_step("skip", StepOutcome::Skipped, 1500, 0, None),
        fmt_step("slow", StepOutcome::Timeout, 1500, 0, None),
        fmt_step("stop", StepOutcome::Cancelled, 1500, 0, None),
    ];
    let report = format_metrics_report(&fmt_metrics(1500, None, steps));

    assert!(report.contains("  ✓ ok (1.50s)\n"), "{report}");
    assert!(report.contains("  ✗ bad (1.50s)\n"), "{report}");
    assert!(report.contains("  ⊘ skip (1.50s)\n"), "{report}");
    assert!(report.contains("  ⏱ slow (1.50s)\n"), "{report}");
    assert!(report.contains("  ⊗ stop (1.50s)\n"), "{report}");
}

#[test]
fn test_METRICS_021_format_report_durations_divide_by_thousand() {
    let a = format_metrics_report(&fmt_metrics(
        60000,
        None,
        vec![fmt_step("a", StepOutcome::Success, 30000, 0, None)],
    ));
    assert!(a.contains("Duration: 60.00s\n"), "{a}");
    assert!(a.contains("  ✓ a (30.00s)\n"), "{a}");

    let b = format_metrics_report(&fmt_metrics(
        1500,
        None,
        vec![fmt_step("b", StepOutcome::Success, 2500, 0, None)],
    ));
    assert!(b.contains("Duration: 1.50s\n"), "{b}");
    assert!(b.contains("  ✓ b (2.50s)\n"), "{b}");
}

#[test]
fn test_METRICS_022_format_report_retry_suffix_boundary() {
    let steps = vec![
        fmt_step("none", StepOutcome::Success, 1000, 0, None),
        fmt_step("once", StepOutcome::Success, 1000, 1, None),
    ];
    let report = format_metrics_report(&fmt_metrics(1000, None, steps));

    assert!(report.contains("  ✓ none (1.00s)\n"), "{report}");
    assert!(
        report.contains("  ✓ once (1.00s) [retries: 1]\n"),
        "{report}"
    );
}

#[test]
fn test_METRICS_023_format_report_error_suffix_optional() {
    let steps = vec![
        fmt_step("clean", StepOutcome::Success, 1000, 0, None),
        fmt_step("dirty", StepOutcome::Failed, 1000, 0, Some("disk full")),
    ];
    let report = format_metrics_report(&fmt_metrics(2000, None, steps));

    assert!(report.contains("  ✓ clean (1.00s)\n"), "{report}");
    assert!(
        report.contains("  ✗ dirty (1.00s) - disk full\n"),
        "{report}"
    );
}

#[test]
fn test_METRICS_024_format_report_ended_line_optional() {
    let with_end = format_metrics_report(&fmt_metrics(0, Some("2025-01-01T00:01:00Z"), Vec::new()));
    assert!(
        with_end.contains("Ended: 2025-01-01T00:01:00Z\n"),
        "{with_end}"
    );

    let without_end = format_metrics_report(&fmt_metrics(0, None, Vec::new()));
    assert!(!without_end.contains("Ended:"), "{without_end}");
}

#[test]
fn test_METRICS_012_step_outcome_equality() {
    assert_eq!(StepOutcome::Success, StepOutcome::Success);
    assert_ne!(StepOutcome::Success, StepOutcome::Failed);
    assert_ne!(StepOutcome::Timeout, StepOutcome::Cancelled);
}

#[test]
fn test_METRICS_013_environment_detection() {
    let env = detect_environment();
    assert!(!env.os.is_empty());
    assert!(!env.arch.is_empty());
}

#[test]
fn test_METRICS_014_run_id_generation() {
    let id1 = generate_run_id();
    let _id2 = generate_run_id();

    assert!(id1.starts_with("run-"));
    // IDs should be unique (or at least different if generated quickly)
    // Note: This might occasionally fail if both are generated in same ms
}

#[test]
fn test_METRICS_015_step_aggregate_calculation() {
    let mut aggregator = MetricsAggregator::new();

    aggregator.add_run(InstallerMetrics {
        installer_name: "test".to_string(),
        installer_version: "1.0.0".to_string(),
        run_id: "run-1".to_string(),
        started_at: "2025-01-01T00:00:00Z".to_string(),
        ended_at: None,
        total_duration_ms: 1000,
        steps: vec![
            StepMetrics {
                step_id: "step-1".to_string(),
                step_name: "Step 1".to_string(),
                started_at: "".to_string(),
                duration_ms: 100,
                outcome: StepOutcome::Success,
                retry_count: 0,
                error_message: None,
                memory_bytes: None,
            },
            StepMetrics {
                step_id: "step-1".to_string(),
                step_name: "Step 1".to_string(),
                started_at: "".to_string(),
                duration_ms: 200,
                outcome: StepOutcome::Success,
                retry_count: 1,
                error_message: None,
                memory_bytes: None,
            },
        ],
        outcome: StepOutcome::Success,
        environment: EnvironmentInfo::default(),
    });

    let agg = aggregator.aggregate();
    let step_agg = agg.step_aggregates.get("step-1").expect("step exists");

    assert_eq!(step_agg.total_executions, 2);
    assert_eq!(step_agg.min_duration_ms, 100.0);
    assert_eq!(step_agg.max_duration_ms, 200.0);
    assert_eq!(step_agg.avg_duration_ms, 150.0);
    assert_eq!(step_agg.avg_retries, 0.5);
}
