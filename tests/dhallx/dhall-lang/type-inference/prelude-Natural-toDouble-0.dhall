-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Natural/toDouble/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Double}}
