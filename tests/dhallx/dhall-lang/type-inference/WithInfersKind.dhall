-- RUN: %dhall --check %lang/tests/type-inference/success/unit/WithInfersKindA.dhall | FileCheck %s

-- CHECK: {{Optional [{] x : Natural [}]}}
