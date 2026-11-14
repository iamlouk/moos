-- RUN: %dhall --check %lang/tests/type-inference/success/unit/DoubleLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Double}}
