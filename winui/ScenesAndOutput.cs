using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.Storage;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record Scene(string Name, JsonElement Look, int? BuiltIn);
    private readonly TextBox sceneName = new() { Header = "Scene name", PlaceholderText = "Name the current look", MaxLength = 40 };
    private readonly ListView library = new() { MaxHeight = 246, SelectionMode = ListViewSelectionMode.Single };
    private readonly Button saveScene = new() { Content = "Save current look", Style = StyleFor("AccentButtonStyle"), IsEnabled = false };
    private readonly Button swap = new() { Content = "Swap with previous look" };
    private readonly Button apply = new() { Content = "Apply" }, update = new() { Content = "Update…" }, remove = new() { Content = "Delete…" };
    private readonly Button relink = new() { Content = "Locate replacement photo…", Visibility = Visibility.Collapsed };
    private readonly Border details = new();
    private readonly TextBlock count = Hint("");
    private readonly ComboBox scale = new() { Header = "Window size", HorizontalAlignment = HorizontalAlignment.Stretch,
        Items = { "Fit screen", "1:1   Canvas resolution", "Half" }, SelectedIndex = 0 };
    private readonly TextBlock outputSize = Wrap(""), outputShortcut = Wrap("");
    private readonly Button openOutput = new(), closeOutput = new() { Content = "Close output" };
    private readonly Button send = new() { Content = "Send picture…", Style = StyleFor("AccentButtonStyle") };
    private readonly Button blank = new() { Content = "Blank output", Style = StyleFor("AccentButtonStyle") };
    private readonly Button showData = new() { Content = "Show data folder", Visibility = Visibility.Collapsed };
    private Scene? SelectedScene => (library.SelectedItem as ListViewItem)?.Tag as Scene;
    private bool writable, full;

    private static FrameworkElement DescribeScene(JsonElement look)
    {
        var background = look.GetProperty("background");
        string fill = background.GetProperty("fill").ToString();
        string mask = background.GetProperty("mask").ToString();
        if (mask == "Chroma") mask = "Color key";
        var fields = new StackPanel { Spacing = 5 };
        void Field(string name, string value, bool numeric = false)
        {
            var content = RustyUi.Cell(value, numeric);
            content.TextWrapping = TextWrapping.Wrap;
            fields.Children.Add(RustyUi.Cells((Caption(name), 1), (content, 1.65)));
        }
        Field("Zoom", $"{look.GetProperty("framing").GetProperty("zoom")}%", true);
        Field("Filter", look.GetProperty("color").GetProperty("filter").ToString());
        Field("Background", fill == "Original" ? fill : $"{fill} · {mask}");
        if (fill == "Photo")
        {
            var path = Hint(background.GetProperty("file").ToString());
            path.IsTextSelectionEnabled = true;
            fields.Children.Add(path);
        }
        return RustyUi.Inset(fields);
    }

    private FrameworkElement Scenes()
    {
        AutomationProperties.SetName(library, "Built-in and saved scenes");
        AutomationProperties.SetHelpText(library, "Select to review a scene. Press Enter or double-click to apply it.");
        update.Visibility = remove.Visibility = Visibility.Collapsed;
        apply.IsEnabled = false;
        library.SelectionChanged += (_, _) =>
        {
            var selected = SelectedScene;
            update.Visibility = remove.Visibility = ShowIf(selected is { BuiltIn: null });
            relink.Visibility = ShowIf(selected is { BuiltIn: null } && selected.Look.GetProperty("background").GetProperty("fill").GetString() == "Photo");
            apply.IsEnabled = selected != null;
            details.Child = selected == null ? Hint("Choose a scene to see its settings.") : DescribeScene(selected.Look);
        };
        async Task LoadSelectedAsync()
        {
            if (SelectedScene is not { } choice) return;
            if (choice.BuiltIn is int index) await ApplyAsync(new { op = "apply", source = "builtin", index });
            else await ApplyAsync(new { op = "apply", source = "saved", name = choice.Name, expected = choice.Look });
        }
        apply.Click += async (_, _) => await GuardAsync(LoadSelectedAsync);
        relink.Click += async (_, _) => await GuardAsync(async () =>
        {
            if (SelectedScene is { BuiltIn: null } scene && await OpenFileAsync(".jpg", ".jpeg", ".png") is { } path)
                await ImportBackgroundAsync([path], scene);
        });
        library.DoubleTapped += async (_, _) => await GuardAsync(LoadSelectedAsync);
        library.KeyDown += async (_, args) =>
        {
            if (args.Key != VirtualKey.Enter) return;
            args.Handled = true;
            await GuardAsync(LoadSelectedAsync);
        };
        swap.Click += async (_, _) => await GuardAsync(() => ApplyAsync(new { op = "apply", source = "swap" }, true));
        saveScene.Click += async (_, _) => await GuardAsync(SaveSceneAsync);
        sceneName.KeyDown += async (_, args) =>
        {
            if (args.Key != VirtualKey.Enter || !saveScene.IsEnabled) return;
            args.Handled = true;
            await GuardAsync(SaveSceneAsync);
        };
        showData.Click += async (_, _) => await GuardAsync(() => ShowFolderAsync("scenes"));
        sceneName.TextChanged += (_, _) => ReviewName();
        update.Click += async (_, _) => await GuardAsync(() => ChangeSceneAsync(false));
        remove.Click += async (_, _) => await GuardAsync(() => ChangeSceneAsync(true));
        saveScene.VerticalAlignment = VerticalAlignment.Bottom;
        var save = Card(Column(RustyUi.Pair(sceneName, saveScene, 380, 1.1), count, showData,
            Hint("Scenes store settings and the path to a background photo. They never include video, the room reference or camera permissions.")));
        var reset = ActionButton("Reset all settings", () => ApplyAsync(new { op = "apply", source = "reset" }));
        var reload = ActionButton("Reload", () => CommandAsync(new { op = "scenes" }));
        var catalog = Card(Column(Row(Heading("Looks"), new Grid(), reload), library, details,
            RustyUi.Toolbar(apply, update, remove), relink, RustyUi.Toolbar(swap, reset)));
        return Column(catalog, save);
    }

    private Scene? NamedScene() => library.Items.OfType<ListViewItem>().Select(item => item.Tag).OfType<Scene>()
        .FirstOrDefault(scene => scene.BuiltIn == null && scene.Name.Equals(sceneName.Text.Trim(), StringComparison.OrdinalIgnoreCase));

    private void ReviewName()
    {
        bool existing = NamedScene() != null;
        saveScene.Content = existing ? "Update named scene…" : "Save current look";
        saveScene.IsEnabled = writable && !string.IsNullOrWhiteSpace(sceneName.Text) && (existing || !full);
    }

    private Task SaveSceneAsync()
    {
        if (!saveScene.IsEnabled || !CanEdit) return Task.CompletedTask;
        if (NamedScene() is { } existing) return ChangeSceneAsync(false, existing);
        return RunAsync(async () =>
        {
            var name = sceneName.Text.Trim();
            await CommandAsync(new { op = "save", name });
            sceneDirty = false;
            sceneName.Text = "";
            SelectScene(name);
            Notify("Scene saved on this PC.", InfoBarSeverity.Success);
        });
    }

    private Task ApplyAsync(object request, bool swapLooks = false) => RunAsync(async () =>
    {
        if (!swapLooks && (sceneDirty || previousDirty) && !await ConfirmAsync("Replace the current look?",
            "Save a scene first to keep changes permanently. The current look will become the previous comparison, replacing the old one.", "Replace")) return;
        bool wasSending = sending;
        await CommandAsync(request);
        (sceneDirty, previousDirty) = (swapLooks && previousDirty, sceneDirty);
        if (wasSending) Notify("Output is black. Review the new look, then choose Send picture again.");
        if (!haveRoom && room.Visibility == Visibility.Visible && masks.Visibility == Visibility.Visible)
        {
            GoTo(1);
            Notify("Sample the empty room to finish this scene.");
        }
    });

    private Task ChangeSceneAsync(bool delete, Scene? target = null) => RunAsync(async () =>
    {
        if (!writable || (target ?? SelectedScene) is not { BuiltIn: null } scene) return;
        string text = delete ? "This removes the scene, not the referenced photo." : "The current look will replace this saved scene.";
        if (!await ConfirmAsync(delete ? "Delete scene?" : "Update scene?", $"{scene.Name}\n\n{text}", delete ? "Delete" : "Update")) return;
        await CommandAsync(new { op = delete ? "remove" : "update", name = scene.Name, expected = scene.Look, confirmed = true });
        if (!delete)
        {
            sceneDirty = false;
            sceneName.Text = "";
            SelectScene(scene.Name);
        }
        Notify(delete ? "Scene removed." : "Scene updated.", InfoBarSeverity.Success);
    });

    private void ShowScenes(JsonElement data)
    {
        var previous = SelectedScene;
        library.Items.Clear();
        void Add(JsonElement preset, int? builtIn)
        {
            var scene = new Scene(preset.GetProperty("name").GetString() ?? "", preset.GetProperty("look"), builtIn);
            var canvas = scene.Look.GetProperty("canvas");
            var ratio = canvas.GetProperty("aspect").GetString() switch
            {
                "Tall" => "9:16", "Square" => "1:1", "Classic" => "4:3", _ => "16:9"
            };
            var pixels = canvas.GetProperty("resolution").GetString() switch { "Small" => 360, "Full" => 1080, _ => 720 };
            string origin = builtIn == null ? "Saved" : "Built-in";
            var name = RustyUi.Cell(scene.Name);
            name.TextWrapping = TextWrapping.Wrap;
            var title = new StackPanel { Spacing = 2, Children = { name, Caption(origin) } };
            var dimensions = new StackPanel { Spacing = 2, Children = {
                RustyUi.Cell(ratio, true), RustyUi.Cell($"{pixels} px", true, true) } };
            var line = new ListViewItem
            {
                Style = StyleFor("ResultItem"), Tag = scene,
                Content = RustyUi.Cells((title, 2.45), (dimensions, 1))
            };
            AutomationProperties.SetName(line, $"{scene.Name}, {origin}, {ratio}, {pixels} pixel short edge");
            library.Items.Add(line);
        }
        writable = data.TryGetProperty("saved", out var saved);
        showData.Visibility = ShowIf(!writable);
        full = writable && saved.GetArrayLength() >= 24;
        if (writable)
        {
            foreach (var preset in saved.EnumerateArray()) Add(preset, null);
            count.Text = full ? "All 24 scenes are used. Update or remove one first." :
                saved.GetArrayLength() == 0 ? "No saved scenes yet. Name a look to keep it on this PC." : $"{saved.GetArrayLength()} of 24 saved scenes";
        }
        else
        {
            count.Text = data.GetProperty("error").GetString() ?? "Scene library unavailable.";
            Notify(count.Text, InfoBarSeverity.Warning);
        }
        int index = 0;
        foreach (var preset in data.GetProperty("builtins").EnumerateArray()) Add(preset, index++);
        sceneName.IsEnabled = writable;
        ReviewName();
        if (previous != null) SelectScene(previous.Name, previous.BuiltIn);
        if (library.SelectedIndex == -1 && library.Items.Count > 0) library.SelectedIndex = 0;
    }

    private void SelectScene(string name, int? builtIn = null)
    {
        foreach (ListViewItem item in library.Items)
        {
            if (item.Tag is not Scene scene || scene.Name != name || scene.BuiltIn != builtIn) continue;
            library.SelectedItem = item;
            library.ScrollIntoView(item);
            break;
        }
    }

    private FrameworkElement Output()
    {
        openOutput.Click += async (_, _) => await GuardAsync(OpenOutputAsync);
        send.Click += async (_, _) => await GuardAsync(SendAsync);
        blank.Click += async (_, _) => await GuardAsync(() => CommandAsync(new { op = "blank" }));
        closeOutput.Click += async (_, _) => await GuardAsync(CloseOutputAsync);
        var controls = Card(Column(Heading("Clean window"), outputSize, scale, openOutput,
            RustyUi.Toolbar(send, blank, closeOutput), RustyUi.Inset(outputShortcut),
            Hint("Drag anywhere in the borderless window to move it. Keep it open and restored.")));
        static Grid Step(string number, string text)
        {
            var badge = RustyUi.Badge(number);
            badge.VerticalAlignment = VerticalAlignment.Top;
            return Row(badge, Wrap(text), new Grid());
        }
        var guide = Card(Column(Heading("Use with OBS"),
            Step("1", "Add Window Capture and choose Rusty Webcam - Clean Output. Use Windows Graphics Capture and turn off Capture Cursor."),
            Step("2", "Select Send picture. Fit the source to the OBS canvas and check its preview. Start Virtual Camera in OBS, then choose it in your meeting app."),
            Step("3", "Blank the output and verify black before stopping OBS. Other apps can retain the last frame."),
            Hint("For black video check Mute and Send picture. Reopen the OBS source or try BitBlt. Don't select the OBS virtual camera as Webcam's input.")));
        var snapshots = Card(Column(Heading("PNG snapshots"),
            Hint("Ctrl+S saves the processed picture locally. Use Ctrl+Shift+S to choose another destination."),
            ActionButton("Show snapshots folder", () => ShowFolderAsync("snapshots"))));
        return Column(controls, guide, snapshots);
    }

    private async Task ShowFolderAsync(string kind)
    {
        var data = await CallAsync(new { op = "folder", kind });
        var folder = await StorageFolder.GetFolderFromPathAsync(data.GetProperty("path").GetString());
        if (!await Launcher.LaunchFolderAsync(folder)) Notify("Could not open the folder.", InfoBarSeverity.Warning);
    }

    private Task OpenOutputAsync() => RunAsync(async () =>
    {
        string detail = "A separate borderless window will appear behind other windows. It starts black and enables the global Ctrl+Alt+M mute shortcut, if available. Resizing blanks the picture.";
        if (!await ConfirmAsync(outputOpen ? "Center and blank output?" : "Open clean output?", detail, outputOpen ? "Resize and blank" : "Open window")) return;
        string size = scale.SelectedIndex switch { 1 => "native", 2 => "half", _ => "fit" };
        openingUntil = Environment.TickCount64 + 5000;
        try { await CommandAsync(new { op = "open_output", scale = size, confirmed = true }); }
        catch (PreviewException) { openingUntil = 0; throw; }
    });

    private Task SendAsync() => RunAsync(async () =>
    {
        if (!ready || !outputOpen || sending || outputFailed) return;
        if (await ConfirmAsync("Send the processed picture?",
            "Anyone viewing or capturing the clean window can see the picture. Effects can reveal room details. Blank output to stop sending before you close it.",
            "Send picture")) await CommandAsync(new { op = "send", confirmed = true });
    });

    private Task CloseOutputAsync() => RunAsync(async () =>
    {
        if (sending) await CommandAsync(new { op = "blank" });
        if (!await ConfirmAsync("Close clean output?",
            "Check that the capture is black, then stop any external sharing first. Other apps may keep the last frame.", "Close output")) return;
        openingUntil = 0;
        await CommandAsync(new { op = "close_output" });
    });

    private void UpdateOutput(JsonElement output)
    {
        if (outputOpen || outputFailed) openingUntil = 0;
        bool opening = !outputOpen && Environment.TickCount64 < openingUntil;
        openOutput.Content = outputOpen ? "Center, resize and blank…" : "Open clean output…";
        outputAction.Content = sending ? "Blank output" : outputOpen ? "Send picture…" : "Open clean output…";
        outputDetails.Content = outputOpen || outputFailed ? "Close output" : "OBS setup";
        openOutput.IsEnabled = !opening && !outputFailed;
        send.IsEnabled = ready && outputOpen && !outputFailed && !sending;
        send.Visibility = ShowIf(!sending);
        blank.Visibility = ShowIf(sending);
        blank.IsEnabled = sending;
        closeOutput.Visibility = ShowIf(outputOpen || outputFailed);
        closeOutput.IsEnabled = outputOpen || outputFailed;
        outputInfo.Text = outputFailed ? "Clean output failed. Close and reopen the window."
            : !outputOpen ? opening ? "Opening clean output…" : "Clean output closed"
            : !sending ? "Clean output  ·  Black"
            : mode == "Muted" ? "Muted  ·  Output will return on unmute"
            : mode == "Waiting" ? "Output armed  ·  Waiting for video"
            : mode == "Frozen" ? "Sending frozen picture" : "Sending picture to clean output";
        var size = output.GetProperty("size");
        outputSize.Text = outputOpen ? $"{size[0]} × {size[1]}  ·  {outputInfo.Text}" :
            outputFailed || opening ? outputInfo.Text : "Starts black behind other windows. Choose Send picture to share video.";
        outputShortcut.Text = output.GetProperty("shortcut").GetBoolean()
            ? "Ctrl+Alt+M mutes globally while the output window is open. Esc mutes in either window."
            : outputOpen ? "Ctrl+Alt+M unavailable. Use Mute here or Esc in either window."
            : "Esc mutes the camera here. Ctrl+M toggles mute, Ctrl+F freezes and Ctrl+Q stops capture.";
    }
}
