-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListIndexedEmptyA.dhall | FileCheck %s

-- CHECK: {{\\T : Type -> \[\] : List [{] index : Natural, value : T [}]}}
