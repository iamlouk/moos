-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionEmptyKindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{][}]}}
