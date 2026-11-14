-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Natural/toDouble/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Double}}
