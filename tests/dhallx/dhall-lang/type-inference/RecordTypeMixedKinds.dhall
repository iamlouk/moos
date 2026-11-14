-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeMixedKindsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
