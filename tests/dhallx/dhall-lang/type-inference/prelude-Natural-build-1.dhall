-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Natural/build/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
