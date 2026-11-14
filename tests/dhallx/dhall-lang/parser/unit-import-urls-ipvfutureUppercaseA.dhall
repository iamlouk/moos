-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/ipvfutureUppercaseA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{http://\[V9\.o\*\.\]\?/}}
