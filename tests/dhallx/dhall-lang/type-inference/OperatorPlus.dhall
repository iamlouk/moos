-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorPlusA.dhall | FileCheck %s

-- CHECK: {{Natural}}
