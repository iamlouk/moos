-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/shifted/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List [{] index : Natural, value : Bool [}]}}
