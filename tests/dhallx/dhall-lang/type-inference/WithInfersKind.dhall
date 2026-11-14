-- RUN: %dhall --check %lang/tests/type-inference/success/unit/WithInfersKindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Optional [{] x : Natural [}]}}
