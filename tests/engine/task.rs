use std::{
    sync::mpsc::{RecvTimeoutError, channel},
    time::{Duration, Instant},
};

use xastge::task::Task;

const PATIENCE: Duration = Duration::from_secs(5);

fn wait<T: Send + 'static>(task: &Task<T>) -> Option<T> {
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        if let Some(value) = task.take() {
            return Some(value);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

#[test]
fn finished_work_is_taken_once() {
    let task = Task::spawn(|_| Some(42));

    assert_eq!(wait(&task), Some(42));
    assert_eq!(task.take(), None);
    assert_eq!(task.progress(), 1.0);
}

#[test]
fn work_that_gives_up_leaves_nothing() {
    let (done, finished) = channel();
    let task: Task<u32> = Task::spawn(move |_| {
        done.send(()).ok();
        None
    });

    finished.recv_timeout(PATIENCE).expect("work runs");
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(task.take(), None);
}

#[test]
fn progress_is_visible_while_running() {
    let (reported, seen) = channel();
    let (release, released) = channel::<()>();
    let task = Task::spawn(move |context| {
        context.report(0.5);
        reported.send(()).ok();
        released.recv().ok();
        Some(())
    });

    seen.recv_timeout(PATIENCE).expect("work reports progress");
    assert_eq!(task.progress(), 0.5);
    release.send(()).unwrap();
    assert_eq!(wait(&task), Some(()));
}

#[test]
fn dropping_a_task_cancels_it() {
    let (start, started) = channel::<()>();
    let (answer, answered) = channel();
    let task = Task::spawn(move |context| {
        started.recv().ok();
        answer.send(context.is_cancelled()).ok();
        Some(())
    });

    drop(task);
    start.send(()).ok();

    match answered.recv_timeout(PATIENCE) {
        Ok(cancelled) => assert!(cancelled),
        Err(RecvTimeoutError::Disconnected) => {}
        Err(RecvTimeoutError::Timeout) => panic!("task neither ran nor was dropped"),
    }
}
