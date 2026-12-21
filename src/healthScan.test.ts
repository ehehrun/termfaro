import assert from "node:assert/strict";
import test from "node:test";
import {
  applyHealthScanEvent,
  healthHostConclusion,
  healthMetric,
  healthScanDraftError,
  newHealthScanChecks,
  newHealthScanTask,
  replaceHealthChecks,
} from "./healthScan.ts";
import type {
  HealthCheckResult,
  HealthScanChecks,
  HealthScanHostResult,
  HealthScanRun,
} from "./types.ts";

function host(
  overrides: Partial<HealthScanHostResult> = {},
): HealthScanHostResult {
  return {
    hostId: "host#1",
    name: "原主机",
    hostname: "example.test",
    port: 2222,
    credentialName: "原凭据",
    startedAt: 10,
    endedAt: 20,
    status: "completed",
    checks: [],
    docker: [],
    error: null,
    ...overrides,
  };
}
function check(
  status: HealthCheckResult["status"],
  value: number | null = null,
): HealthCheckResult {
  return {
    kind: "disk",
    name: "/原始挂载",
    status,
    value,
    unit: "%",
    detail: "原始信息",
  };
}
function run(): HealthScanRun {
  return {
    id: "run#1",
    taskId: "task#1",
    taskName: "原任务",
    startedAt: 10,
    endedAt: null,
    status: "running",
    hosts: [host({ status: "queued" }), host({ hostId: "host#2" })],
  };
}

test("新任务保留原始主机 ID，去重且不同任务不共享可变配置", () => {
  const first = newHealthScanTask("健康扫描", [
    " raw#host ",
    " raw#host ",
    "host-2",
  ]);
  const second = newHealthScanTask("健康扫描", [], [first]);
  assert.equal(first.name, "健康扫描 1");
  assert.equal(second.name, "健康扫描 2");
  assert.deepEqual(first.hostIds, [" raw#host ", "host-2"]);
  assert.notEqual(first.id, second.id);
  first.checks.disk!.mounts.push("/data");
  first.checks.ports.push(443);
  assert.deepEqual(second.checks.disk!.mounts, []);
  assert.deepEqual(second.checks.ports, []);
  assert.deepEqual(first.checks.cpu, { warning: 85, critical: 95 });
  assert.deepEqual(first.checks.disk, {
    warning: 15,
    critical: 5,
    mounts: ["/data"],
  });
});

test("保存要求名称、主机与至少一项检查，所有单机覆盖同样检查", () => {
  const task = newHealthScanTask("Health Scan");
  task.name = "";
  assert.equal(healthScanDraftError(task), "请填写扫描任务名称。");
  task.name = "Scan";
  assert.equal(healthScanDraftError(task), "请选择需要扫描的主机。");
  task.hostIds = ["host#1"];
  assert.equal(healthScanDraftError(task), null);
  const disabled: HealthScanChecks = {
    cpu: null,
    memory: null,
    disk: null,
    docker: null,
    nginx: null,
    ports: [],
  };
  task.overrides = [{ hostId: "host#1", checks: disabled }];
  assert.equal(healthScanDraftError(task), "请至少启用一项检查。");
  disabled.ports.push(443);
  assert.equal(healthScanDraftError(task), null);
});

test("已用比例阈值向上更严重，磁盘可用比例向下更严重，拒绝非有限百分比", () => {
  const task = { ...newHealthScanTask("Scan", ["h"]), name: "Scan" };
  for (const [warning, critical] of [
    [-1, 95],
    [85, 101],
    [95, 85],
    [NaN, 95],
    [85, Infinity],
  ]) {
    task.checks.cpu = { warning, critical };
    assert.notEqual(healthScanDraftError(task), null);
  }
  task.checks.cpu = { warning: 85, critical: 95 };
  task.checks.disk = { warning: 5, critical: 15, mounts: [] };
  assert.notEqual(healthScanDraftError(task), null);
  task.checks.disk = { warning: 15, critical: 5, mounts: [] };
  assert.equal(healthScanDraftError(task), null);
});

test("早到主机事件重放在初始回执后，不覆盖其他主机原始数据", () => {
  const initial = run();
  const result = host({ status: "completed", checks: [check("normal", 30)] });
  const updated = applyHealthScanEvent(initial, {
    type: "host",
    runId: initial.id,
    result,
  });
  assert.equal(updated.hosts[0], result);
  assert.equal(updated.hosts[1], initial.hosts[1]);
  assert.equal(initial.hosts[0].status, "queued");
  const finished = { ...updated, status: "completed" as const, endedAt: 40 };
  assert.equal(
    applyHealthScanEvent(updated, { type: "finished", run: finished }),
    finished,
  );
});

test("旧运行事件、验证事件、持久化错误不能改写检查结果或假装成功", () => {
  const initial = run();
  assert.equal(
    applyHealthScanEvent(initial, {
      type: "host",
      runId: "old",
      result: host(),
    }),
    initial,
  );
  assert.equal(
    applyHealthScanEvent(initial, {
      type: "finished",
      run: { ...initial, id: "old" },
    }),
    initial,
  );
  assert.equal(
    applyHealthScanEvent(initial, {
      type: "error",
      runId: initial.id,
      message: "保存失败",
    }),
    initial,
  );
  assert.equal(
    applyHealthScanEvent(initial, {
      type: "auth",
      runId: initial.id,
      hostId: "host#1",
      promptId: "p",
      prompt: "OTP",
      kind: "secret",
      error: null,
    }),
    initial,
  );
});

test("未知、未完成、空检查和不支持均不会显示正常", () => {
  for (const status of [
    "queued",
    "authenticating",
    "scanning",
    "failed",
  ] as const)
    assert.equal(
      healthHostConclusion(host({ status, checks: [check("normal", 30)] })),
      "unknown",
    );
  assert.equal(healthHostConclusion(host()), "unknown");
  assert.equal(
    healthHostConclusion(host({ status: "unsupported" })),
    "unsupported",
  );
  assert.equal(
    healthHostConclusion(host({ status: "cancelled" })),
    "cancelled",
  );
  assert.equal(
    healthHostConclusion(
      host({ checks: [check("normal", 30), check("unknown")] }),
    ),
    "unknown",
  );
  assert.equal(
    healthHostConclusion(
      host({ checks: [check("normal", 30), check("unsupported")] }),
    ),
    "unknown",
  );
  assert.equal(
    healthHostConclusion(host({ checks: [check("normal", 30)] })),
    "normal",
  );
});

test("已确认异常优先于部分未知，不把已知风险降成正常或未知", () => {
  assert.equal(
    healthHostConclusion(
      host({ checks: [check("warning", 12), check("unknown")] }),
    ),
    "warning",
  );
  assert.equal(
    healthHostConclusion(
      host({
        checks: [check("warning", 12), check("critical", 2), check("unknown")],
      }),
    ),
    "critical",
  );
});

test("磁盘展示最低实际可用率，缺失指标不制造零值", () => {
  const lowest = check("critical", 2);
  const partial = host({
    checks: [check("normal", 60), check("unknown"), lowest],
  });
  assert.equal(healthMetric(partial, "disk"), lowest);
  assert.equal(healthMetric(partial, "cpu"), null);
  assert.equal(
    healthMetric(host({ checks: [check("unknown")] }), "disk"),
    null,
  );
  assert.equal(
    healthMetric(host({ checks: [check("critical", 0)] }), "disk")!.value,
    0,
  );
});

test("默认与单机设置分别修改，不更改原字段、主机 ID 或其他覆盖", () => {
  const task = {
    ...newHealthScanTask("Scan", [" raw#host ", "other"]),
    name: "Scan",
  };
  const first = newHealthScanChecks();
  const updated = replaceHealthChecks(task, " raw#host ", first);
  assert.equal(updated.checks, task.checks);
  assert.deepEqual(updated.overrides, [
    { hostId: " raw#host ", checks: first },
  ]);
  assert.deepEqual(task.overrides, []);
  const second = newHealthScanChecks();
  const withOther = replaceHealthChecks(updated, "other", second);
  const replacement = { ...newHealthScanChecks(), ports: [443] };
  const replaced = replaceHealthChecks(withOther, " raw#host ", replacement);
  assert.equal(replaced.overrides[0].checks, replacement);
  assert.equal(replaced.overrides[1], withOther.overrides[1]);
  const defaultChanged = replaceHealthChecks(replaced, null, replacement);
  assert.equal(defaultChanged.checks, replacement);
  assert.equal(defaultChanged.overrides, replaced.overrides);
});
