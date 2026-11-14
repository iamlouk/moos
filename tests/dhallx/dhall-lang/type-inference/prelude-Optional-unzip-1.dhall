-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Optional/unzip/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] _1 : Optional Text, _2 : Optional Bool [}]}}
