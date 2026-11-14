-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordSelectionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
