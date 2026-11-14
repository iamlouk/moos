-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/basicHttpA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{http://example\.com/someFile\.dhall}}
