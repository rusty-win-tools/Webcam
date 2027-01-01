using System.Runtime.InteropServices.WindowsRuntime;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.ApplicationModel.DataTransfer;
using Windows.Foundation;
using Windows.Storage;
using Windows.System;
using Windows.UI;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly ComboBox devices = new() { PlaceholderText = "Choose a camera", HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly ComboBox profiles = new() { HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly Button find = new() { Content = "Find cameras" };
    private readonly Button start = new() { Content = "Start camera…", Style = StyleFor("AccentButtonStyle") };
    private readonly Button freeze = new() { Content = "Freeze" }, mute = new() { Content = "Mute" }, stop = new() { Content = "Stop" };
    private readonly Button snapshot = new() { Content = "Snapshot" }, saveAs = new() { Content = "Save as…" };
    private readonly Button showLast = new() { Content = "Show last" };
    private readonly Button outputAction = new(), outputDetails = new();
    private readonly Panel outputActions = RustyUi.Toolbar();
    private readonly TextBlock badge = Label("Camera off"), inputInfo = Hint(""), outputInfo = Wrap("");
    private readonly TextBlock inputSize = RustyUi.Cell("", true), rate = RustyUi.Cell("", true), canvasSize = RustyUi.Cell("", true);
    private readonly TextBlock rateTitle = RustyUi.Cell("Processing", true, true);
    private readonly TextBlock empty = Heading("Camera off"), guidance = Hint("");
    private readonly Border cameraPrompt = new() { IsHitTestVisible = false };
    private readonly ProgressBar working = new() { IsIndeterminate = true, Visibility = Visibility.Collapsed };
    private readonly Grid frame = new(), gridLines = new() { IsHitTestVisible = false };
    private readonly Image picture = new() { Stretch = Stretch.Fill };
    private readonly CheckBox guides = new() { Content = "Preview grid only" };
    private readonly List<ContentControl> editors = [];
    private readonly DispatcherTimer clock = new() { Interval = TimeSpan.FromMilliseconds(65) };
    private Task? initializing;
    private ulong discovery;
    private int current, version;
    private string mode = "Off";
    private bool busy, checking, ready, sending, outputOpen, outputFailed, initialized, closing, panning, stopping;
    private long openingUntil;
    private string? jobTitle;
    private string? lastSnapshot;
    private bool Active => mode != "Off";
    private bool CanEdit => initialized && !busy && !closing && !stopping && mode is not ("Frozen" or "Muted");

    private static TextBlock Wrap(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap };
    private static TextBlock Hint(string text)
    {
        var hint = Caption(text);
        hint.TextWrapping = TextWrapping.Wrap;
        return hint;
    }

    private static StackPanel Column(params UIElement[] items)
    {
        var panel = new StackPanel { Spacing = 10 };
        foreach (var item in items) panel.Children.Add(item);
        return panel;
    }

    private void BuildPages()
    {
        BuildShortcutHelp();
        var commands = RustyUi.Toolbar(new Border { MinHeight = 32, Child = badge }, start, freeze, mute, stop);
        var monitor = Monitor();
        void Page(string title, string icon, FrameworkElement settings)
        {
            int index = editors.Count;
            var slot = new Border { VerticalAlignment = VerticalAlignment.Top };
            var panel = new ContentControl { Content = settings, HorizontalContentAlignment = HorizontalAlignment.Stretch };
            editors.Add(panel);
            var controls = new ScrollViewer { Content = panel, VerticalAlignment = VerticalAlignment.Top };
            const double split = 728;
            var view = new ScrollViewer { Content = RustyUi.Pair(slot, controls, split, 1.58) };
            view.SizeChanged += (_, e) =>
            {
                bool stacked = e.NewSize.Width < split;
                slot.Height = stacked ? Math.Clamp(e.NewSize.Height * .84, 500, 720) : Math.Max(385, e.NewSize.Height);
                controls.MaxHeight = stacked ? double.PositiveInfinity : slot.Height;
                controls.VerticalScrollMode = stacked ? ScrollMode.Disabled : ScrollMode.Auto;
            };
            AddPage(title, icon, view, async () =>
            {
                current = index;
                if (monitor.Parent is Border old) old.Child = null;
                slot.Child = monitor;
                await EnsureReadyAsync();
                Refresh();
                if (current == 3 && index == 3) await CommandAsync(new { op = "scenes" });
            }, commands);
        }
        Page("Framing", "\uE722", Framing());
        Page("Background", "\uE91B", Background());
        Page("Color", "\uE790", Grading());
        Page("Scenes", "\uE8A9", Scenes());
        Page("Output", "\uE7F4", Output());
        devices.SelectionChanged += (_, _) => Refresh();
        find.Click += async (_, _) => await GuardAsync(FindAsync);
        start.Click += async (_, _) => await GuardAsync(StartAsync);
        freeze.Click += async (_, _) => await GuardAsync(FreezeAsync);
        mute.Click += async (_, _) => await GuardAsync(MuteAsync);
        stop.Click += async (_, _) => await GuardAsync(() => SafetyAsync("stop"));
        outputAction.Click += async (_, _) => await GuardAsync(() => sending
            ? CommandAsync(new { op = "blank" }) : outputOpen ? SendAsync() : OpenOutputAsync());
        outputDetails.Click += async (_, _) => await GuardAsync(async () =>
        {
            if (outputOpen || outputFailed) await CloseOutputAsync();
            else GoTo(4);
        });
        snapshot.Click += async (_, _) => await GuardAsync(() => SnapshotAsync(true));
        saveAs.Click += async (_, _) => await GuardAsync(() => SnapshotAsync(false));
        showLast.Click += async (_, _) => await GuardAsync(ShowLastAsync);
        AddAccelerator(VirtualKey.Escape, VirtualKeyModifiers.None, async () => await GuardAsync(() => SafetyAsync("mute")));
        AddAccelerator(VirtualKey.M, VirtualKeyModifiers.Control, async () => await GuardAsync(MuteAsync));
        AddAccelerator(VirtualKey.F, VirtualKeyModifiers.Control, async () => await GuardAsync(FreezeAsync));
        AddAccelerator(VirtualKey.Q, VirtualKeyModifiers.Control, async () => await GuardAsync(() => SafetyAsync("stop")));
        AddAccelerator(VirtualKey.O, VirtualKeyModifiers.Control, async () => await GuardAsync(ChoosePhotoAsync));
        AddAccelerator(VirtualKey.S, VirtualKeyModifiers.Control, async () => await GuardAsync(() => SnapshotAsync(true)));
        AddAccelerator(VirtualKey.S, VirtualKeyModifiers.Control | VirtualKeyModifiers.Shift,
            async () => await GuardAsync(() => SnapshotAsync(false)));
        foreach (var (button, text) in new[] {
            (freeze, "Hold or resume the current picture (Ctrl+F)"), (mute, "Toggle black video (Ctrl+M). Esc only mutes."),
            (stop, "Release the camera and forget the room sample (Ctrl+Q)"), (snapshot, "Save a full-size PNG (Ctrl+S)"),
            (saveAs, "Name a PNG and choose a folder (Ctrl+Shift+S)") })
            ToolTipService.SetToolTip(button, text);
        ReceivePathsAsync = ImportBackgroundAsync;
        Root.AllowDrop = true;
        Root.DragOver += (_, args) =>
        {
            args.AcceptedOperation = CanEdit && args.DataView.Contains(StandardDataFormats.StorageItems)
                ? DataPackageOperation.Copy : DataPackageOperation.None;
        };
        Root.Drop += async (_, args) =>
        {
            if (!CanEdit || !args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            var deferral = args.GetDeferral();
            try
            {
                await GuardAsync(async () =>
                {
                    var files = await args.DataView.GetStorageItemsAsync();
                    if (files.Count != 1 || files[0] is not StorageFile file || string.IsNullOrWhiteSpace(file.Path))
                        throw new ArgumentException("Drop one local JPEG or PNG background.");
                    await ImportBackgroundAsync([file.Path]);
                });
            }
            finally { deferral.Complete(); }
        };
        clock.Tick += async (_, _) =>
        {
            if (checking || closing || stopping) return;
            checking = true;
            int before = version;
            try
            {
                await GuardAsync(async () =>
                {
                    var response = await CallAsync(new { op = "poll" });
                    if (!closing && before == version) Receive(response);
                });
            }
            finally { checking = false; }
        };
        CanClosePreviewAsync = CloseStudioAsync;
        Refresh();
    }

    private void BuildShortcutHelp()
    {
        var button = IconButton("\uE765", "Keyboard shortcuts (F1)");
        button.Margin = new(6);
        var keys = Column(Heading("Shortcuts"));
        foreach (var (chord, description) in new[] {
            ("Ctrl+1–5", "Switch pages"), ("Ctrl+M", "Toggle mute"), ("Esc", "Mute only"),
            ("Ctrl+Alt+M", "Global mute when available"), ("Ctrl+F", "Freeze or resume"), ("Ctrl+Q", "Stop camera"),
            ("Ctrl+O", "Choose a background"), ("Ctrl+S", "Snapshot"), ("Ctrl+Shift+S", "Save as"),
            ("Ctrl+B", "Toggle navigation"), ("Ctrl+Alt+J", "Worksets and guide") })
        {
            var action = Wrap(description);
            action.VerticalAlignment = VerticalAlignment.Center;
            keys.Children.Add(RustyUi.Cells((RustyUi.Badge(chord), 1.2), (action, 2)));
        }
        button.Flyout = new Flyout { Content = new ScrollViewer { Content = keys, MaxHeight = 390 } };
        Navigation.PaneFooter = button;
        AddAccelerator(VirtualKey.F1, VirtualKeyModifiers.None, () => button.Flyout.ShowAt(button));
    }

    private FrameworkElement Monitor()
    {
        AutomationProperties.SetName(devices, "Camera input");
        AutomationProperties.SetName(profiles, "Preferred input mode");
        AutomationProperties.SetName(picture, "Processed camera preview. Drag to pan a zoomed or cropped image.");
        inputInfo.VerticalAlignment = VerticalAlignment.Center;
        var source = Column(Row(new FontIcon { Glyph = "\uE722", FontSize = 16 }, inputInfo, find),
            RustyUi.Pair(devices, profiles, 384, 1.45), working);
        for (int i = 0; i < 3; i++)
        {
            gridLines.ColumnDefinitions.Add(new());
            gridLines.RowDefinitions.Add(new());
        }
        var gridInk = new SolidColorBrush(Color.FromArgb(155, 255, 255, 255));
        for (int i = 0; i < 9; i++)
        {
            var cell = new Border { BorderBrush = gridInk, BorderThickness = new(i % 3 == 0 ? 0 : 2, i < 3 ? 0 : 2, 0, 0) };
            Grid.SetRow(cell, i / 3);
            Grid.SetColumn(cell, i % 3);
            gridLines.Children.Add(cell);
        }
        frame.Children.Add(picture);
        frame.Children.Add(gridLines);
        guides.Click += (_, _) => Refresh();
        Point? origin = null;
        uint? pointer = null;
        double panX = 0, panY = 0;
        async Task MoveAsync(Point to)
        {
            if (origin is not Point from || picture.ActualWidth <= 0 || picture.ActualHeight <= 0) return;
            panX += (to.X - from.X) / picture.ActualWidth;
            panY += (to.Y - from.Y) / picture.ActualHeight;
            origin = to;
            if (panning || !CanEdit || panX == 0 && panY == 0) return;
            panning = true;
            try
            {
                await RunAsync(async () =>
                {
                    while (mode == "Live" && current == 0 && (panX != 0 || panY != 0))
                    {
                        var drag = new[] { Math.Clamp(panX, -2, 2), Math.Clamp(panY, -2, 2) };
                        panX = panY = 0;
                        var before = committed;
                        await CommandAsync(new { op = "pan", drag });
                        sceneDirty |= !JsonElement.DeepEquals(before, committed);
                        await Task.Delay(30);
                    }
                });
            }
            finally { panning = false; panX = panY = 0; }
        }
        picture.PointerPressed += (_, e) =>
        {
            if (current != 0 || mode != "Live" || busy || !e.GetCurrentPoint(picture).Properties.IsLeftButtonPressed) return;
            if (!picture.CapturePointer(e.Pointer)) return;
            pointer = e.Pointer.PointerId;
            origin = e.GetCurrentPoint(picture).Position;
        };
        picture.PointerCaptureLost += (_, _) => { origin = null; pointer = null; };
        picture.PointerMoved += async (_, e) =>
        {
            if (pointer != e.Pointer.PointerId) return;
            var to = e.GetCurrentPoint(picture).Position;
            await GuardAsync(() => MoveAsync(to));
        };
        picture.PointerReleased += async (_, e) =>
        {
            if (pointer != e.Pointer.PointerId) return;
            var move = MoveAsync(e.GetCurrentPoint(picture).Position);
            picture.ReleasePointerCapture(e.Pointer);
            await GuardAsync(() => move);
        };
        empty.TextAlignment = guidance.TextAlignment = TextAlignment.Center;
        empty.TextWrapping = TextWrapping.Wrap;
        var message = Column(new FontIcon { Glyph = "\uE722", FontSize = 28 }, empty, guidance);
        message.VerticalAlignment = VerticalAlignment.Center;
        cameraPrompt.Child = RustyUi.Inset(message);
        var area = new Grid { Height = 300, CornerRadius = new(10),
            Background = new SolidColorBrush(Microsoft.UI.Colors.Black), Children = {
                new Viewbox { Child = frame, Stretch = Stretch.Uniform }, cameraPrompt } };
        static Grid Readout(TextBlock input, TextBlock fps, TextBlock canvas) =>
            RustyUi.Cells((input, 1.2), (fps, 1), (canvas, 1.2));
        var readings = new StackPanel { Spacing = 4, Children = {
            Readout(RustyUi.Cell("Input", true, true), rateTitle, RustyUi.Cell("Canvas", true, true)),
            Readout(inputSize, rate, canvasSize) } };
        outputActions.Children.Add(outputAction);
        outputActions.Children.Add(outputDetails);
        var footer = Column(readings, RustyUi.Toolbar(snapshot, saveAs, showLast),
            RustyUi.Inset(Column(outputInfo, outputActions)));
        var content = Column(source, area, footer);
        var view = new ScrollViewer { Content = content };
        void FitPreview(object sender, SizeChangedEventArgs e) =>
            area.Height = Math.Clamp(view.ActualHeight - source.ActualHeight - footer.ActualHeight - 2 * content.Spacing, 200, 900);
        view.SizeChanged += FitPreview;
        source.SizeChanged += FitPreview;
        footer.SizeChanged += FitPreview;
        return view;
    }

    private Task EnsureReadyAsync()
    {
        if (initializing == null || initializing.IsFaulted) initializing = InitAsync();
        return initializing;
    }

    private async Task InitAsync()
    {
        var data = await CallAsync(new { op = "init" });
        foreach (var item in data.GetProperty("profiles").EnumerateArray()) profiles.Items.Add(item.GetString() ?? "");
        profiles.SelectedIndex = 0;
        natural = data.GetProperty("look");
        Receive(data);
        initialized = true;
        Refresh();
    }

    private async Task RunAsync(Func<Task> work)
    {
        if (busy || closing || stopping || !initialized) return;
        busy = true;
        Refresh();
        try
        {
            if (writing is { IsCompleted: false }) await writing;
            await work();
        }
        finally { busy = false; Refresh(); }
    }

    private async Task<JsonElement> CommandAsync(object request)
    {
        var data = await CallAsync(request);
        if (data.TryGetProperty("job", out var ticket))
        {
            var job = ticket.GetUInt64();
            jobTitle = data.GetProperty("title").GetString();
            Refresh();
            try
            {
                do
                {
                    await Task.Delay(60);
                    data = await CallAsync(new { op = "check_job", job });
                } while (data.TryGetProperty("job", out _));
            }
            finally { jobTitle = null; Refresh(); }
        }
        Receive(data);
        return data;
    }

    private Task FindAsync() => RunAsync(async () =>
    {
        if (Active || !await ConfirmAsync("Find cameras?",
            "List enabled video inputs on this PC. No video is read until you select and start a camera.", "Find cameras")) return;
        devices.Items.Clear();
        inputInfo.Text = "Finding video inputs…";
        var data = await CommandAsync(new { op = "devices", confirmed = true });
        discovery = data.GetProperty("discovery").GetUInt64();
        foreach (var item in data.GetProperty("devices").EnumerateArray())
            devices.Items.Add($"{devices.Items.Count + 1}  ·  {item.GetString()}");
        devices.SelectedIndex = -1;
        if (devices.Items.Count == 0)
            Notify("No video inputs found. Check the camera connection and Windows camera access, then try again.", InfoBarSeverity.Warning);
    });

    private Task StartAsync() => RunAsync(async () =>
    {
        if (Active || devices.SelectedIndex < 0) return;
        if (!await ConfirmAsync("Start this camera?",
            $"{devices.SelectedItem}  ·  {profiles.SelectedItem}\n\nVideo only. No microphone or recording. Nothing is sent to clean output until you choose Send picture.",
            "Start camera")) return;
        await CommandAsync(new { op = "start", confirmed = true, discovery, device = devices.SelectedIndex, profile = profiles.SelectedIndex });
    });

    private async Task SafetyAsync(string op)
    {
        if (!Active || closing || stopping) return;
        version++;
        picture.Source = null;
        if (op == "stop")
        {
            stopping = true;
            Refresh();
        }
        try { await CommandAsync(new { op }); }
        finally
        {
            if (op == "stop") { stopping = false; Refresh(); }
        }
    }

    private Task MuteAsync() => mode == "Muted" ? ResumeAsync() : SafetyAsync("mute");
    private Task FreezeAsync() => mode == "Frozen" ? ResumeAsync() : RunAsync(async () =>
    {
        if (mode == "Live" && ready) await CommandAsync(new { op = "freeze" });
    });

    private Task ResumeAsync() => RunAsync(async () =>
    {
        if (sending && !await ConfirmAsync("Resume clean output?", "Fresh live video will be sent to the clean output window.", "Resume")) return;
        await CommandAsync(new { op = "resume", confirmed = sending });
    });

    private Task SnapshotAsync(bool quick) => RunAsync(async () =>
    {
        if (!ready) return;
        var time = DateTime.Now;
        var ticket = (await CommandAsync(new { op = "begin_snapshot" })).GetProperty("ticket").GetUInt64();
        bool saved = false;
        try
        {
            string? name = null;
            if (!quick)
            {
                var fileName = new TextBox { Header = "PNG file name", MaxLength = 100, MinWidth = 250,
                    Text = $"Webcam-{time:yyyyMMdd-HHmmss}" };
                var prompt = new ContentDialog
                {
                    XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = "Name this snapshot",
                    Content = Column(fileName, Wrap("The processed frame is held in memory until you save or cancel. Existing files are never replaced.")),
                    PrimaryButtonText = "Choose folder…", CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Primary
                };
                fileName.TextChanged += (_, _) => prompt.IsPrimaryButtonEnabled = !string.IsNullOrWhiteSpace(fileName.Text);
                if (await prompt.ShowAsync() != ContentDialogResult.Primary) return;
                name = fileName.Text.Trim();
            }
            string? folder = quick ? null : await OpenFolderAsync();
            if (!quick && folder == null) return;
            string target = folder == null ? @"%LOCALAPPDATA%\Rusty\Webcam.WinUI\Snapshots" :
                $"{folder.TrimEnd('\\')}\\{name}{(name?.EndsWith(".png", StringComparison.OrdinalIgnoreCase) == true ? "" : ".png")}";
            if (!await ConfirmAsync("Save a PNG snapshot?",
                $"Save the picture from when you clicked to {target}.\n\nShared folders may sync this picture to other devices. Existing files will not be replaced.",
                "Save snapshot")) return;
            var data = await CommandAsync(new { op = "snapshot", ticket, confirmed = true, quick, folder, name });
            saved = true;
            lastSnapshot = data.GetProperty("path").GetString();
            ToolTipService.SetToolTip(showLast, lastSnapshot);
            Notify($"Snapshot saved  ·  {lastSnapshot}", InfoBarSeverity.Success);
        }
        finally
        {
            if (!saved) await CommandAsync(new { op = "cancel_snapshot", ticket });
        }
    });

    private async Task ShowLastAsync()
    {
        if (lastSnapshot == null) return;
        var file = await StorageFile.GetFileFromPathAsync(lastSnapshot);
        var folder = await file.GetParentAsync();
        var options = new FolderLauncherOptions();
        options.ItemsToSelect.Add(file);
        if (!await Launcher.LaunchFolderAsync(folder, options))
            Notify("Could not open the snapshot folder.", InfoBarSeverity.Warning);
    }

    private static void ShowPixels(Image target, JsonElement buffer)
    {
        var dimensions = buffer.GetProperty("size");
        int w = dimensions[0].GetInt32(), h = dimensions[1].GetInt32();
        var pixels = buffer.GetProperty("pixels").GetBytesFromBase64();
        if (w is <= 0 or > 960 || h is <= 0 or > 960 || pixels.Length != 4 * w * h)
            throw new InvalidDataException("Invalid preview dimensions.");
        if (target.Source is not WriteableBitmap image || image.PixelWidth != w || image.PixelHeight != h)
        {
            image = new WriteableBitmap(w, h);
            target.Source = image;
        }
        using (var stream = image.PixelBuffer.AsStream()) stream.Write(pixels);
        image.Invalidate();
    }

    private void Receive(JsonElement data)
    {
        var state = data.GetProperty("state");
        mode = state.GetProperty("mode").GetString() ?? "Off";
        ready = state.GetProperty("ready").GetBoolean();
        var output = state.GetProperty("output");
        outputOpen = output.GetProperty("open").GetBoolean();
        outputFailed = output.GetProperty("failed").GetBoolean();
        sending = output.GetProperty("sending").GetBoolean();
        var input = state.GetProperty("input");
        var size = state.GetProperty("size");
        bool hasInput = input[0].GetInt32() > 0;
        inputSize.Text = hasInput ? $"{input[0]} × {input[1]}" : "—";
        rateTitle.Text = mode == "Frozen" ? "Last rate" : "Processing";
        rate.Text = hasInput ? $"{state.GetProperty("fps").GetDouble():0} fps" : "—";
        canvasSize.Text = $"{size[0]} × {size[1]}";
        if (!state.GetProperty("has_picture").GetBoolean()) picture.Source = null;
        if (!stopping && data.TryGetProperty("frame", out var buffer))
        {
            ShowPixels(picture, buffer);
            frame.Width = buffer.GetProperty("size")[0].GetInt32();
            frame.Height = buffer.GetProperty("size")[1].GetInt32();
        }
        if (data.TryGetProperty("background_preview", out var backdrop))
        {
            if (backdrop.ValueKind == JsonValueKind.Null) photoPreview.Source = null;
            else ShowPixels(photoPreview, backdrop);
        }
        if (data.TryGetProperty("look", out var look)) FillControls(look);
        if (data.TryGetProperty("library", out var library)) ShowScenes(library);
        if (data.TryGetProperty("error", out var error)) Notify(error.GetString() ?? "Camera stopped.", InfoBarSeverity.Error);
        UpdateOutput(output);
        UpdateRoom(state);
        swap.IsEnabled = state.GetProperty("can_swap").GetBoolean();
        Refresh();
    }

    private void Refresh()
    {
        if (closing) return;
        bool idle = initialized && !busy && !stopping;
        bool canSelect = idle && !Active;
        find.Visibility = start.Visibility = ShowIf(!Active);
        find.Content = devices.Items.Count == 0 ? "Find cameras" : "Refresh";
        find.IsEnabled = profiles.IsEnabled = canSelect;
        devices.IsEnabled = canSelect && devices.Items.Count != 0;
        start.IsEnabled = canSelect && devices.SelectedIndex >= 0;
        stop.Visibility = freeze.Visibility = mute.Visibility = ShowIf(Active);
        freeze.Content = mode == "Frozen" ? "Resume" : "Freeze";
        mute.Content = mode == "Muted" ? "Unmute" : "Mute";
        stop.IsEnabled = !stopping;
        freeze.IsEnabled = idle && ready;
        mute.IsEnabled = !stopping && (mode != "Muted" || idle);
        snapshot.IsEnabled = saveAs.IsEnabled = ready && idle;
        showLast.Visibility = ShowIf(lastSnapshot != null);
        outputActions.Visibility = ShowIf(current != 4 || busy && sending);
        outputAction.IsEnabled = sending || (idle && !outputFailed && openingUntil <= Environment.TickCount64 && (!outputOpen || ready));
        outputDetails.IsEnabled = idle;
        working.Visibility = ShowIf(stopping || busy && !panning || mode == "Waiting");
        badge.Text = stopping ? "Stopping" : Active ? mode : "Camera off";
        string title = $"Rusty Webcam  ·  {badge.Text}";
        if (Title != title) Title = title;
        inputInfo.Text = mode switch
        {
            _ when jobTitle != null => $"{jobTitle}…",
            "Frozen" or "Muted" => "Camera still on. Resume to edit or Stop to release.",
            "Live" when sampling => roomState.Text,
            "Live" when !haveRoom && room.Visibility == Visibility.Visible && masks.Visibility == Visibility.Visible =>
                "Sample the empty room in Background to enable snapshots and clean output.",
            _ => "Video only  ·  No microphone or automatic recording"
        };
        gridLines.Visibility = ShowIf(current == 0 && guides.IsChecked == true && picture.Source != null);
        cameraPrompt.Visibility = ShowIf(picture.Source == null);
        if (picture.Source == null)
        {
            cameraPrompt.VerticalAlignment = Active ? VerticalAlignment.Center : VerticalAlignment.Stretch;
            (empty.Text, guidance.Text) = stopping ? ("Stopping", "Releasing the camera…") : mode switch
            {
                "Muted" => ("Muted  ·  Camera still on", "Unmute for live video or Stop to release the camera."),
                "Off" when jobTitle != null => ("Camera off", $"{jobTitle}…"),
                "Off" when devices.Items.Count == 0 && discovery != 0 =>
                    ("No cameras found", "Check Windows camera access and the connection, then choose Find cameras."),
                "Off" when devices.Items.Count == 0 => ("Private until you start", "Choose Find cameras to list inputs without reading video."),
                "Off" when devices.SelectedIndex < 0 => ("Choose a camera", "Select a video input and preferred mode above."),
                "Off" => ("Ready to start", "Choose Start camera to review the input. Clean output stays black until you send a picture."),
                _ => ("Waiting for video", "The preview will appear when a fresh frame arrives.")
            };
        }
        for (int i = 0; i < editors.Count; i++) editors[i].IsEnabled = i == 4 ? idle : CanEdit;
        if (Active || outputOpen || Environment.TickCount64 < openingUntil)
        {
            if (!clock.IsEnabled) clock.Start();
        }
        else clock.Stop();
    }

    private async Task<bool> CloseStudioAsync()
    {
        if (stopping) return false;
        if (busy)
        {
            if (Active) await SafetyAsync("stop");
            Notify("Finish or cancel the current action before closing.");
            return false;
        }
        if (sending)
        {
            await CommandAsync(new { op = "blank" });
            if (!await ConfirmAsync("Close Webcam and clean output?",
                "Output has been blanked. Verify black and stop any external capture first. Other apps may keep the last frame.", "Close")) return false;
        }
        if ((sceneDirty || previousDirty || !string.IsNullOrWhiteSpace(sceneName.Text)) && !await ConfirmAsync("Discard unsaved looks?",
            "Unsaved names, framing, color and background changes, including the previous look, will be lost. Saved scenes and snapshots are unaffected.", "Discard")) return false;
        closing = true;
        version++;
        clock.Stop();
        try
        {
            if (writing is { IsCompleted: false }) await writing;
            if (Active || outputOpen || openingUntil > Environment.TickCount64) await CommandAsync(new { op = "shutdown" });
            return true;
        }
        finally { closing = false; Refresh(); }
    }

    partial void OnPreviewClosed()
    {
        closing = true;
        clock.Stop();
        picture.Source = null;
        photoPreview.Source = null;
    }
}
