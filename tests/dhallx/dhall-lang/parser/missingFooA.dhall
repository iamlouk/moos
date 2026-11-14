-- RUN: %dhall --parse %lang/tests/parser/success/missingFooA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{missingFoo}}
