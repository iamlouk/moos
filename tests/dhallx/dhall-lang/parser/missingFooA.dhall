-- RUN: %dhall --parse %lang/tests/parser/success/missingFooA.dhall | FileCheck %s

-- CHECK: {{missingFoo}}
