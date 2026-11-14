-- RUN: %dhall --parse %lang/tests/parser/success/unit/AssertPrecedenceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{assert : T U ≡ T U}}
