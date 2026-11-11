-- RUN: %dhall --parse %lang/tests/parser/success/unit/AssertA.dhall | FileCheck %s

-- CHECK: {{assert : T ≡ T}}
