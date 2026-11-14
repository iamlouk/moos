-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeMixedKinds2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
