// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Task-queue regression tests.

use ai_sol_opencode::store::db::init_db;
use ai_sol_opencode::store::tasks::{enqueue_task, fail_task, get_task};
use ai_sol_opencode::types::{EnqueueTaskInput, TaskStatus};

#[test]
fn failing_task_dead_letters_after_max_attempts() {
    init_db(":memory:").expect("in-memory db");

    let task = enqueue_task(EnqueueTaskInput { kind: "boom".into(), max_attempts: Some(3), ..Default::default() })
        .expect("enqueue");

    let mut last = None;
    for _ in 0..5 {
        last = fail_task(&task.id, "boom").expect("fail");
        if last.as_ref().map(|t| t.status) == Some(TaskStatus::Dead) {
            break;
        }
    }

    let final_task = get_task(&task.id).expect("get").expect("task exists");
    assert_eq!(final_task.status, TaskStatus::Dead);
    assert_eq!(final_task.attempts, 3);
}
