-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeMixedKinds3A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
