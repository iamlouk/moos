-- RUN: %dhall --parse %lang/tests/parser/success/unit/AssertPrecedenceA.dhall | FileCheck %s

-- CHECK: {{assert : T U ≡ T U}}
