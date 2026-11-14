-- RUN: %dhall --check %lang/tests/type-inference/success/preferMixedRecordsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] bar : Type, foo : Natural [}]}}
