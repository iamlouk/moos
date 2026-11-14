-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListIndexedEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> \[\] : List [{] index : Natural, value : T [}]}}
