// Benennt bekannte Symbole und schreibt danach alle Funktionen als C-Code raus.
// Fertige Teile bleiben liegen, ein Abbruch kostet also höchstens die gerade offenen.
// Argumente: <Ausgabeordner> <Threads> <Symboltabelle oder -> [höchstens so viele Teile]
import ghidra.app.decompiler.DecompInterface;
import ghidra.app.decompiler.DecompileResults;
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;
import ghidra.program.model.listing.Function;
import ghidra.program.model.mem.MemoryBlock;
import ghidra.program.model.symbol.SourceType;
import ghidra.util.task.TaskMonitor;

import java.io.File;
import java.io.PrintWriter;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

public class PurahExport extends GhidraScript {
    static final int PER_FILE = 1000;
    long base;

    @Override
    protected void run() throws Exception {
        String[] args = getScriptArgs();
        File out = new File(args[0]);
        int threads = Integer.parseInt(args[1]);
        int limit = args.length > 3 ? Integer.parseInt(args[3]) : Integer.MAX_VALUE;
        out.mkdirs();
        base = currentProgram.getImageBase().getOffset();
        if (!args[2].equals("-")) {
            applySymbols(Path.of(args[2]));
        }
        List<Function> functions = new ArrayList<>();
        for (Function f : currentProgram.getFunctionManager().getFunctions(true)) {
            if (!f.isExternal() && !f.isThunk()) {
                functions.add(f);
            }
        }
        writeIndex(functions, new File(out, "functions.tsv"));

        int files = Math.min(limit, (functions.size() + PER_FILE - 1) / PER_FILE);
        ExecutorService pool = Executors.newFixedThreadPool(threads);
        List<Future<?>> jobs = new ArrayList<>();
        for (int i = 0; i < files; i++) {
            File target = new File(out, String.format("shard_%05d.c", i));
            if (target.exists()) {
                continue;
            }
            int from = i * PER_FILE;
            int to = Math.min(functions.size(), from + PER_FILE);
            jobs.add(pool.submit(() -> {
                writePart(functions.subList(from, to), target);
                return null;
            }));
        }
        int done = files - jobs.size();
        println("PURAH " + done + "/" + files);
        for (Future<?> job : jobs) {
            job.get();
            println("PURAH " + ++done + "/" + files);
        }
        pool.shutdown();
    }

    void applySymbols(Path table) throws Exception {
        for (String line : Files.readAllLines(table, StandardCharsets.UTF_8)) {
            String[] parts = line.split("\t");
            if (parts.length < 2) {
                continue;
            }
            // ghidra würde aus :: nen namespace machen wollen
            String name = parts[1].replace("::", "__").replaceAll("[^A-Za-z0-9_~.$<>]", "_");
            try {
                Address at = toAddr(base + Long.parseLong(parts[0], 16));
                MemoryBlock block = currentProgram.getMemory().getBlock(at);
                if (block == null || !block.isExecute()) {
                    createLabel(at, name, true, SourceType.IMPORTED);
                    continue;
                }
                Function f = getFunctionAt(at);
                if (f == null) {
                    disassemble(at);
                    f = createFunction(at, name);
                }
                if (f != null) {
                    f.setName(name, SourceType.IMPORTED);
                }
            } catch (Exception e) {
                println("Symbol " + name + ": " + e.getMessage());
            }
        }
    }

    void writeIndex(List<Function> functions, File target) throws Exception {
        File temp = new File(target.getPath() + ".tmp");
        try (PrintWriter w = new PrintWriter(temp, StandardCharsets.UTF_8)) {
            for (int i = 0; i < functions.size(); i++) {
                Function f = functions.get(i);
                w.printf("%x\t%x\t%05d\t%s\n", f.getEntryPoint().getOffset() - base,
                         f.getBody().getNumAddresses(), i / PER_FILE, f.getName());
            }
        }
        Files.move(temp.toPath(), target.toPath(), StandardCopyOption.REPLACE_EXISTING);
    }

    DecompInterface open() {
        DecompInterface decompiler = new DecompInterface();
        decompiler.openProgram(currentProgram);
        return decompiler;
    }

    void writePart(List<Function> functions, File target) throws Exception {
        File temp = new File(target.getPath() + ".tmp");
        DecompInterface decompiler = open();
        try (PrintWriter w = new PrintWriter(temp, StandardCharsets.UTF_8)) {
            for (Function f : functions) {
                w.printf("//// FUNC %x %x %s\n", f.getEntryPoint().getOffset() - base,
                         f.getBody().getNumAddresses(), f.getName());
                DecompileResults r = decompiler.decompileFunction(f, 60, TaskMonitor.DUMMY);
                if (r != null && r.decompileCompleted() && r.getDecompiledFunction() != null) {
                    w.println(r.getDecompiledFunction().getC());
                } else {
                    w.println("// decompilation failed");
                    // der decompiler hängt danach gern fest, also neu starten
                    decompiler.dispose();
                    decompiler = open();
                }
            }
        } finally {
            decompiler.dispose();
        }
        Files.move(temp.toPath(), target.toPath(), StandardCopyOption.REPLACE_EXISTING);
    }
}
