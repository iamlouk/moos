-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordProjectionByTypeWithinFieldSelectionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : Bool, b : Bool, c : Bool [}] -> x\.a}}
