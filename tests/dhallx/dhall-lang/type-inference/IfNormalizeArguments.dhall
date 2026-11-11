-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IfNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{Bool}}
