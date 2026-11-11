-- RUN: %dhall --check %lang/tests/type-inference/success/unit/LetA.dhall | FileCheck %s

-- CHECK: {{Bool}}
