-- RUN: %dhall --check %lang/tests/type-inference/success/unit/DoubleLiteralA.dhall | FileCheck %s

-- CHECK: {{Double}}
