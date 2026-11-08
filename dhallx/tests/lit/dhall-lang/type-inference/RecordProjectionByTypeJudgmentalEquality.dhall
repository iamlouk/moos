-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionByTypeJudgmentalEqualityA.dhall | FileCheck %s

-- CHECK: {{[{] a : forall x : Natural -> Natural [}]}}
