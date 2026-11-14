-- RUN: %dhall --check %lang/tests/type-inference/success/preferMixedRecordsSameFieldA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : Type [}]}}
