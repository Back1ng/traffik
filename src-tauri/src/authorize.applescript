on run argumentsList
    set meterPath to quoted form of (item 1 of argumentsList)
    set socketPath to quoted form of (item 2 of argumentsList)
    set meterCommand to "exec " & meterPath & " " & socketPath
    do shell script meterCommand with administrator privileges with prompt "Traffik запрашивает доступ к сетевым интерфейсам для подсчёта трафика до выхода из приложения."
end run
