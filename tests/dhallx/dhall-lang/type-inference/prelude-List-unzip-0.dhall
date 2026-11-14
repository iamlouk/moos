-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/unzip/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] _1 : List Text, _2 : List Bool [}]}}
