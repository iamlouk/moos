-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordSelectionA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
