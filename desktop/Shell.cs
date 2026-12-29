using System;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Markup;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using J=System.Collections.Generic.Dictionary<string,object>;

namespace GptApi {
partial class Shell : Window {
    [STAThread]
    static int Main(){
        System.Net.ServicePointManager.SecurityProtocol=System.Net.SecurityProtocolType.Tls12;
        var app=new Application();
#if TEST_UI
        return RunTests(app);
#else
        bool acquired;
        using(var unique=new Mutex(true,@"Local\GPT-API-Desktop-"+Build.Origin.GetHashCode(),out acquired)){
            if(!acquired){MessageBox.Show("GPT-API 已经在运行，请切换到已打开的窗口。","GPT-API");return 0;}
            var shell=new Shell();
            app.DispatcherUnhandledException+=(s,e)=>{e.Handled=true;shell.Warn("操作未完成，请核实当前状态后再试。");};
            return app.Run(shell);
        }
#endif
    }
    static readonly string LocalRoot=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"GPT-API");
    static readonly string[] ThemeNames={"初音绿","白色","黑色","樱花粉","晴空蓝"};
    static readonly string[][] ColorsByTheme={
        new[]{"#FBFEFD","#EFF8F6","#FFFFFF","#173B39","#607976","#008779","#D8F1EB","#D0E4DF"},
        new[]{"#FCFCFD","#F3F4F6","#FFFFFF","#202831","#667481","#37465D","#E4EAF1","#DDE3EA"},
        new[]{"#181818","#1B1E1F","#303132","#F0F1F1","#ADB2B2","#0A897C","#2A3030","#383A3A"},
        new[]{"#FFF9FC","#FDEEF5","#FFFFFF","#502541","#825973","#B23D78","#FBD9EA","#F1D0E0"},
        new[]{"#F6FAFF","#EAF3FE","#FFFFFF","#1F365B","#546E93","#2864BE","#DCEBFF","#CDDEF6"}
    };
    int theme;
    Brush bg,rail,paper,ink,muted,accent,soft,edge;
    Brush Hex(string c){var b=(SolidColorBrush)new BrushConverter().ConvertFromString(c);b.Freeze();return b;}
    void Palette(int id){
        theme=Math.Max(0,Math.Min(id,ThemeNames.Length-1));
        Brush[] p=ColorsByTheme[theme].Select(Hex).ToArray();
        bg=p[0];rail=p[1];paper=p[2];ink=p[3];muted=p[4];accent=p[5];soft=p[6];edge=p[7];
        Background=Surface();Foreground=ink;
    }
    readonly ControlTemplate pill=(ControlTemplate)XamlReader.Parse(
        @"<ControlTemplate xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml' TargetType='Button'>
          <Border x:Name='pill' CornerRadius='9' Padding='{TemplateBinding Padding}' Background='{TemplateBinding Background}' BorderBrush='{TemplateBinding BorderBrush}' BorderThickness='{TemplateBinding BorderThickness}'>
            <ContentPresenter HorizontalAlignment='{TemplateBinding HorizontalContentAlignment}' VerticalAlignment='Center' RecognizesAccessKey='False'/>
          </Border><ControlTemplate.Triggers>
            <Trigger Property='IsMouseOver' Value='True'><Setter TargetName='pill' Property='Opacity' Value='0.78'/><Setter TargetName='pill' Property='BorderBrush' Value='#88A3B0'/></Trigger>
            <Trigger Property='IsPressed' Value='True'><Setter TargetName='pill' Property='Opacity' Value='0.57'/></Trigger>
            <Trigger Property='IsEnabled' Value='False'><Setter TargetName='pill' Property='Opacity' Value='0.48'/></Trigger>
          </ControlTemplate.Triggers>
        </ControlTemplate>");
    TextBlock Txt(string text,double size=14,bool bold=false){return new TextBlock{Text=text,FontSize=size,FontWeight=bold?FontWeights.SemiBold:FontWeights.Normal,Foreground=ink,TextWrapping=TextWrapping.Wrap,VerticalAlignment=VerticalAlignment.Center,Margin=new Thickness(4,5,4,5)};}
    TextBlock Note(string text){var t=Txt(text,12);t.Foreground=muted;return t;}
    Button Btn(string text,Action click,bool primary=false){
        var b=new Button{Content=text,Template=pill,Background=primary?accent:paper,Foreground=primary?Brushes.White:ink,BorderThickness=new Thickness(1),BorderBrush=primary?accent:edge,Padding=new Thickness(12,7,12,7),Margin=new Thickness(3),Cursor=Cursors.Hand,FontSize=13,FontWeight=primary?FontWeights.SemiBold:FontWeights.Normal,VerticalContentAlignment=VerticalAlignment.Center};
        b.Click+=(s,e)=>{try{if(click!=null)click();}catch(Exception ex){Warn(ex.Message);}};return b;
    }
    TextBox Box(string text=""){return new TextBox{Text=text,Padding=new Thickness(9,7,9,7),Margin=new Thickness(3),FontSize=14,Background=paper,Foreground=ink,CaretBrush=ink,BorderBrush=edge,VerticalContentAlignment=VerticalAlignment.Center};}
    Border Card(UIElement child,Brush brush,int pad=12,int corners=14){return new Border{Background=brush,Child=child,BorderBrush=edge,BorderThickness=new Thickness(1),Padding=new Thickness(pad),CornerRadius=new CornerRadius(corners)};}
    StackPanel Row(params UIElement[] els){var row=new StackPanel{Orientation=Orientation.Horizontal};foreach(var e in els)row.Children.Add(e);return row;}
    void DockIt(DockPanel d,UIElement e,Dock at){DockPanel.SetDock(e,at);d.Children.Add(e);}
    Image Miku(string key,double size){
        using(var stream=Assembly.GetExecutingAssembly().GetManifestResourceStream("miku-"+key+".png")){
            var bitmap=new BitmapImage();bitmap.BeginInit();bitmap.StreamSource=stream;bitmap.CacheOption=BitmapCacheOption.OnLoad;bitmap.DecodePixelWidth=(int)(size*2);bitmap.EndInit();bitmap.Freeze();
            return new Image{Source=bitmap,Width=size,Height=size,Stretch=Stretch.Uniform};
        }
    }
    ComboBox Choice(string[] values,int active,Action<int> picked){
        var list=new ComboBox{ItemsSource=values,SelectedIndex=active,MinWidth=78,Margin=new Thickness(3),Padding=new Thickness(9,6,9,6),VerticalContentAlignment=VerticalAlignment.Center,Foreground=Brushes.Black,FontSize=13};
        list.Background=paper;list.Foreground=ink;list.BorderBrush=edge;list.Template=pickerStyle;list.Cursor=Cursors.Hand;list.MinHeight=34;
        var item=new Style(typeof(ComboBoxItem));item.Setters.Add(new Setter(Control.ForegroundProperty,ink));item.Setters.Add(new Setter(Control.TemplateProperty,itemStyle));list.ItemContainerStyle=item;
        list.SelectionChanged+=(s,e)=>{if(list.SelectedIndex>=0)picked(list.SelectedIndex);};return list;
    }
    Window TopWindow(){return Application.Current.Windows.OfType<Window>().FirstOrDefault(w=>w.IsActive)??this;}
    Window PanelWindow(string title,int width=800,int height=650){
        var w=new Window{Title="GPT-API  ·  "+title,Width=Math.Min(width,SystemParameters.WorkArea.Width),Height=Math.Min(height,SystemParameters.WorkArea.Height),MinWidth=Math.Min(width,460),MinHeight=Math.Min(height,280),WindowStartupLocation=WindowStartupLocation.CenterOwner,FontFamily=FontFamily,FontSize=14,Background=bg,Foreground=ink,ShowInTaskbar=false};
        if(TopWindow().IsVisible)w.Owner=TopWindow();
        foreach(Type t in new[]{typeof(CheckBox),typeof(RadioButton),typeof(Label),typeof(GroupBox)}){
            var style=new Style(t);style.Setters.Add(new Setter(Control.ForegroundProperty,ink));w.Resources[t]=style;
        }
        return w;
    }
    void Warn(string text){
#if TEST_UI
        throw new Exception(text);
#else
        if(IsVisible)MessageBox.Show(TopWindow(),text,"GPT-API",MessageBoxButton.OK,MessageBoxImage.Information);
#endif
    }
    bool Confirm(string text){return MessageBox.Show(TopWindow(),text,"GPT-API",MessageBoxButton.YesNo,MessageBoxImage.Question,MessageBoxResult.No)==MessageBoxResult.Yes;}
    string Prompt(string title,string label,string old=""){
        var w=PanelWindow(title,460,235);var p=new StackPanel{Margin=new Thickness(22)};var box=Box(old);p.Children.Add(Txt(label));p.Children.Add(box);
        var ok=Btn("确定",()=>{if(box.Text.Trim()!="")w.DialogResult=true;},true);ok.IsDefault=true;
        p.Children.Add(Row(Btn("取消",w.Close),ok));w.Content=p;w.Loaded+=(s,e)=>{box.Focus();box.SelectAll();};return w.ShowDialog()==true?box.Text.Trim():null;
    }
    Shell(){
        Title="GPT-API    ·    Windows 桌面版    "+Build.Version;
        Width=1220;Height=810;MinWidth=860;MinHeight=600;WindowStartupLocation=WindowStartupLocation.CenterScreen;
        FontFamily=new FontFamily("Microsoft YaHei UI");FontSize=14;UseLayoutRounding=true;
        TextOptions.SetTextFormattingMode(this,TextFormattingMode.Display);
        var old=0;try{int.TryParse(File.ReadAllText(Path.Combine(LocalRoot,"theme.txt")),out old);}catch{}
        Palette(old);
        Closing+=(s,e)=>{if(working!=null&&!Confirm("有请求尚未结束。关闭后用量可能需要核对，确认关闭？")){e.Cancel=true;return;}if(working!=null)working.Cancel();SaveHistory();};
        Closed+=(s,e)=>{CloseMenu();StopSchedules();StopEngine();PersonalDisconnect();http.Dispose();};
        PreviewKeyDown+=(s,e)=>{
            if(projectOverlay!=null||selectingWorkspace)return;
            if(Keyboard.Modifiers==(ModifierKeys.Control|ModifierKeys.Shift)&&e.Key==Key.U){e.Handled=true;ShowUpdates();}
            if(Keyboard.Modifiers==ModifierKeys.Control&&UserData!=null&&!B(UserData,"must_change")){
                if(e.Key==Key.N&&working==null){e.Handled=true;NewThread();}
                if(e.Key==Key.K&&working==null){e.Handled=true;SearchChats();}
                if(e.Key==Key.B&&working==null){e.Handled=true;railHidden=!railHidden;BuildWorkspace();}
            }
        };
        Loaded+=(s,e)=>{StartUpdates();};
        Login("");
    }
    string updateVersion="";
    int scheduleCount;
    Button updateButton;
    void SetUpdateBadge(string version){updateVersion=version??"";if(versionDot!=null)versionDot.Visibility=updateVersion==""?Visibility.Collapsed:Visibility.Visible;if(updateButton!=null)updateButton.Content=updateVersion==""?"检查更新   ·   "+Build.Version:"发现新版    "+updateVersion;}
    void SetScheduleBadge(int count){scheduleCount=count;if(scheduleLabel!=null)scheduleLabel.Text="定时任务"+(count>0?"    ·    "+count+" 条新提醒":"");}
    void Login(string info,bool changing=false,bool keyEntry=false){
        CloseMenu();
        keyEntry=keyEntry&&!changing;
        var p=new StackPanel{Width=332};
        p.Children.Add(Miku("icon",58));
        var title=Txt(changing?"修改密码":"GPT-API",23,true);title.HorizontalAlignment=HorizontalAlignment.Center;title.Margin=new Thickness(0,8,0,18);p.Children.Add(title);
        var name=Box(S(UserData,"username"));
        Func<PasswordBox> password=()=>new PasswordBox{Padding=new Thickness(10,9,10,9),Margin=new Thickness(3),Background=paper,BorderBrush=edge,Foreground=ink,CaretBrush=ink,MaxLength=128};
        var pass=password();var next=password();var again=password();
        if(!changing){
            var tabs=new System.Windows.Controls.Primitives.UniformGrid{Rows=1,Columns=2};
            var team=Quiet("团队账号",()=>{pass.Clear();Login("");});
            var key=Quiet("个人 API Key",()=>{pass.Clear();Login("",false,true);});
            (keyEntry?key:team).Background=paper;tabs.Children.Add(team);tabs.Children.Add(key);
            var holderTabs=new Border{Child=tabs,CornerRadius=new CornerRadius(12),Padding=new Thickness(4),Background=rail,Margin=new Thickness(3,0,3,14)};
            p.Children.Add(holderTabs);
        }
        if(keyEntry){
            p.Children.Add(Txt("OpenAI API Key",13,true));pass.MaxLength=512;
            pass.ToolTip="输入 sk- 开头的个人项目密钥";p.Children.Add(pass);
            var intro=Note("仅本次登录使用，退出即清除。直连 OpenAI，费用由该 Key 所属项目承担。");intro.Margin=new Thickness(4,8,4,0);p.Children.Add(intro);
        }else{
            if(!changing){p.Children.Add(Txt("账号",13));p.Children.Add(name);}
            p.Children.Add(Txt(changing?"当前密码":"密码",13));p.Children.Add(pass);
            if(changing){p.Children.Add(Txt("新密码（至少 8 位）"));p.Children.Add(next);p.Children.Add(Txt("确认新密码"));p.Children.Add(again);}
        }
        var error=Note(info);error.Foreground=Hex(theme==2?"#FF9B9B":"#B62443");p.Children.Add(error);
        Button go=null;
        go=Btn(changing?"修改并登录":keyEntry?"使用个人 Key 进入":"登录",async ()=>{
            if((!keyEntry&&!changing&&name.Text.Trim()=="")||pass.SecurePassword.Length==0){error.Text=keyEntry?"请输入 OpenAI API Key。":"请输入账号和密码。";return;}
            if(!keyEntry&&!changing&&(LooksLikeKey(pass.Password)||LooksLikeKey(name.Text))){error.Text="请在「个人 API Key」中输入密钥。";return;}
            if(changing&&(next.Password.Length<8||next.Password!=again.Password)){error.Text="请检查新密码长度和两次输入。";return;}
            p.IsEnabled=false;error.Text="";
            try{
                if(keyEntry){
                    go.Content="正在连接 OpenAI…";
                    using(var cancel=new CancellationTokenSource(TimeSpan.FromSeconds(25))){
                        var connection=PersonalConnect(pass.Password.Trim(),cancel.Token);pass.Clear();
                        session=await connection;
                    }
                }else{
                    session=changing?(J)await Api("password",new{old_password=pass.Password,new_password=next.Password}):(J)await Api("login",new{username=name.Text.Trim(),password=pass.Password});
                }
                pass.Clear();next.Clear();again.Clear();
                if(UserData==null)throw new Exception("登录失败。");
                if(B(UserData,"must_change"))Login("",true);else BeginSession();
            }catch(Exception ex){
                if(keyEntry){pass.Clear();PersonalDisconnect();session=null;go.Content="使用个人 Key 进入";}
                error.Text=ex is OperationCanceledException?"连接超时，请检查网络。":keyEntry&&!(ex is PersonalError)?"无法连接 OpenAI，请检查 Key 和网络。":ex.Message;
            }
            finally{p.IsEnabled=true;}
        },true);go.Height=42;go.IsDefault=true;p.Children.Add(go);
        if(changing)p.Children.Add(Btn("返回登录",()=>LocalLogout("")));
        updateButton=Quiet("检查更新",ShowUpdates);updateButton.Foreground=muted;updateButton.FontSize=12;updateButton.Margin=new Thickness(0,9,0,0);
        SetUpdateBadge(updateVersion);p.Children.Add(updateButton);
        var holder=Card(p,paper,30,20);holder.HorizontalAlignment=HorizontalAlignment.Center;holder.VerticalAlignment=VerticalAlignment.Center;
        Content=new ScrollViewer{Background=Surface(),Content=holder,VerticalScrollBarVisibility=ScrollBarVisibility.Auto,VerticalContentAlignment=VerticalAlignment.Center};
    }
    static bool LooksLikeKey(string input){
        return System.Text.RegularExpressions.Regex.IsMatch(input??"", @"(?:^|[^a-zA-Z0-9])sk-[a-zA-Z0-9_-]{14,}",System.Text.RegularExpressions.RegexOptions.IgnoreCase);
    }
    void BeginSession(){
        generation++;mode="ask";ResetWorkspace();LoadHistory();BuildWorkspace();StartSchedules();
    }
    async void SignOut(){
        if(working!=null){Warn("请先停止当前请求。");return;}
        if(!Confirm("退出当前账号？对话将保留在本机。"))return;
        IsEnabled=false;
        try{if(!PersonalMode)await Api("logout",new{});}catch{}finally{IsEnabled=true;LocalLogout("");}
    }
    void LocalLogout(string notice){
        projectOverlay=null;
        generation++;
        if(working!=null)working.Cancel();
        CloseMenu();StopSchedules();SaveHistory();ResetWorkspace();StopEngine();PersonalDisconnect();http.Dispose();http=NewClient();
        filter=composer=lastReply=null;threads=timeline=null;scroll=null;searchText=project=voice=DataDir="";searchOpen=railHidden=false;versionDot=null;scheduleLabel=null;
        session=null;history=null;activeChat=null;draft="";modelId=effortId="";mode="ask";attached.Clear();scheduleCount=0;
        foreach(Window w in OwnedWindows.OfType<Window>().ToArray())w.Close();
        Login(notice);
    }
}
}
