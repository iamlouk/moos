-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/basicHttpsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://raw\.githubusercontent\.com/dhall-lang/dhall-haskell/18e4e9a18dc53271146df3ccf5b4177c3552236b/examples/True}}
