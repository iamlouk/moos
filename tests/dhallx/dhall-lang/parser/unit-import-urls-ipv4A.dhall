-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/ipv4A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://127\.0\.0\.1/index\.dhall}}
