-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Integer/toDouble/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Double}}
