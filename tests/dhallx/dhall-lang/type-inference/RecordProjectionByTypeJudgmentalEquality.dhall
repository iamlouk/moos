-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionByTypeJudgmentalEqualityA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : forall _ : Natural -> Natural [}]}}
